//! The window root: tab strip, split-pane tree, sidebar, navigation bar,
//! status bar, overlays and the window-level command router.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    h_resizable, resizable_panel, v_resizable, Icon, Sizable as _, TitleBar, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::coalesce::Coalesce;
use crate::domain::commands::{available, display_shortcut, Availability, CommandId};
use crate::domain::folder_peek::ExpandedPaths;
use crate::domain::git_graph::{LineDirection, PaletteTarget};
use crate::domain::preview::{DockMode, DockPosition};
use crate::domain::settings::Settings;
use crate::domain::status::{listing_summary, selection_summary};
use crate::domain::titlebar;
use crate::domain::{paths, wire};
use crate::model::pane::PaneState;
use crate::model::peek::PeekSession;
use crate::model::preview::preview_file_for;
use crate::model::workspace::{Axis, Closed, Node, PaneId, Side, Workspace};
use crate::ui::actions::{self, Run, WORKSPACE};
use crate::ui::app_state::AppState;
use crate::ui::cheatsheet::CheatsheetView;
use crate::ui::icons;
use crate::ui::keybindings::KeybindingsView;
use crate::ui::pane::{PaneEvent, PaneView, ToastKind};
use crate::ui::picker::{Picker, PickerEvent, PickerKind};
use crate::ui::preview::{self, PreviewEvent, PreviewView};
use crate::ui::settings::{DialogEvent, SettingsView};
use crate::ui::sidebar;
use crate::ui::theme::{self, Tokens};

/// The file area a top or bottom preview dock always leaves (#699).
const VERTICAL_DOCK_FILE_FLOOR: f32 = 120.;

/// Address-bar autocomplete trailing debounce (`BreadcrumbAutocomplete`).
const SUGGEST_DEBOUNCE: Duration = Duration::from_millis(150);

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
    Keybindings(Entity<KeybindingsView>),
    Cheatsheet(Entity<CheatsheetView>),
}

impl Overlay {
    fn view(&self) -> AnyView {
        match self {
            Overlay::Settings(v) => v.clone().into(),
            Overlay::Keybindings(v) => v.clone().into(),
            Overlay::Cheatsheet(v) => v.clone().into(),
        }
    }
}

/// Navigate the active pane (sidebar rows, breadcrumbs).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct NavigateTo(pub String);

pub struct WorkspaceView {
    model: Workspace,
    panes: HashMap<PaneId, Entity<PaneView>>,
    _pane_subs: HashMap<PaneId, Subscription>,
    next_pane: PaneId,
    /// Closed tabs: each pane's path and its open peeks (#1308; session only).
    closed: Vec<Vec<(String, ExpandedPaths)>>,
    focus: FocusHandle,
    address: Option<(Entity<InputState>, Subscription)>,
    suggestions: Vec<String>,
    suggestion: Option<usize>,
    /// The debounce before the next address-bar listing; replacing it
    /// drops the older one.
    suggest_task: Option<Task<()>>,
    /// Address-bar listings: one `read_dir` in flight (a hung mount must
    /// not park a pool thread per typing pause), the latest wanted text and
    /// its generation. Results of an older generation are dropped.
    suggest_listing: Coalesce<()>,
    suggest_want: Option<String>,
    suggest_gen: u64,
    filter: Option<(Entity<InputState>, Subscription)>,
    picker: Option<(Entity<Picker>, Subscription)>,
    /// Measured breadcrumb strip width (truncation input).
    crumb_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// The preview pane; it follows the active pane's selection.
    preview: Entity<PreviewView>,
    _preview_sub: Subscription,
    /// Settings, keybinding editor or shortcut cheatsheet.
    overlay: Option<(Overlay, Subscription)>,
    /// The settings this window last applied (theme, panes, git, graph).
    applied: Settings,
    _settings_subs: [Subscription; 3],
    /// Sidebar sections the user folded (by title), for this window.
    pub(crate) sidebar_collapsed: std::collections::HashSet<&'static str>,
}

impl WorkspaceView {
    pub fn new(start: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let preview = cx.new(PreviewView::new);
        let preview_sub = cx.subscribe_in(&preview, window, Self::on_preview_event);
        // Settings change from any window, the Settings dialog, commands or
        // settings.json on disk; each window applies what changed to itself.
        let settings_subs = [
            cx.observe_global_in::<AppState>(window, |this, window, cx| {
                this.settings_changed(window, cx)
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                let settings = AppState::get(cx).settings.clone();
                theme::apply_settings(&settings, window, cx);
                window.refresh();
            }),
            // Paths deleted while the window was in the background leave
            // the history when the user comes back (`visibilitychange`).
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    AppState::request_prune(cx);
                } else {
                    // Leaving the window ends any marquee drag.
                    for pane in this.panes.values() {
                        pane.update(cx, |p, cx| p.cancel_marquee(cx));
                    }
                }
            }),
        ];
        AppState::request_prune(cx);
        let applied = AppState::get(cx).settings.clone();
        theme::apply_settings(&applied, window, cx);
        let mut view = Self {
            model: Workspace::new(1),
            panes: HashMap::new(),
            _pane_subs: HashMap::new(),
            next_pane: 2,
            closed: Vec::new(),
            focus: cx.focus_handle(),
            address: None,
            suggestions: Vec::new(),
            suggestion: None,
            suggest_task: None,
            suggest_listing: Coalesce::default(),
            suggest_want: None,
            suggest_gen: 0,
            filter: None,
            picker: None,
            crumb_width: std::rc::Rc::new(std::cell::Cell::new(f32::MAX)),
            preview,
            _preview_sub: preview_sub,
            overlay: None,
            applied,
            _settings_subs: settings_subs,
            sidebar_collapsed: Default::default(),
        };
        let state = view.initial_pane_state(&start, cx);
        view.insert_pane(1, state, window, cx);
        view.focus_active(window, cx);
        view
    }

    fn initial_pane_state(&self, path: &str, cx: &App) -> PaneState {
        let settings = &AppState::get(cx).settings;
        let mut state = PaneState::new(path);
        state.view = settings.view_mode();
        state.set_show_hidden(settings.show_hidden);
        state
    }

    fn insert_pane(
        &mut self,
        id: PaneId,
        state: PaneState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<PaneView> {
        let pane = cx.new(|cx| PaneView::new(id, state, cx));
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

    fn alloc_pane(&mut self) -> PaneId {
        let id = self.next_pane;
        self.next_pane += 1;
        id
    }

    pub fn active_pane(&self) -> Entity<PaneView> {
        self.panes[&self.model.active_pane()].clone()
    }

    /// The open Quick Open / command palette, if any.
    /// The address bar's folder suggestions, in display order.
    pub fn address_suggestions(&self) -> &[String] {
        &self.suggestions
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
        self.overlay.as_ref().map(|(o, _)| o)
    }

    /// Applies settings that changed since this window last looked: list
    /// options to its panes, the theme, and the graph's feature flag.
    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = AppState::get(cx).settings.clone();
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
        if before.show_git_status != now.show_git_status {
            for pane in &panes {
                pane.update(cx, |p, cx| p.git_setting_changed(window, cx));
            }
        }
        if before.enable_git_graph && !now.enable_git_graph {
            let shown: Vec<&Entity<PaneView>> = panes
                .iter()
                .filter(|p| p.read(cx).graph().is_some())
                .collect();
            for pane in shown {
                pane.update(cx, |p, cx| p.toggle_graph(window, cx));
            }
            self.focus_active(window, cx);
        }
        if before.theme != now.theme || before.zoom_level != now.zoom_level {
            theme::apply_settings(&now, window, cx);
            window.refresh();
        }
        self.sync_preview(cx);
        cx.notify();
    }

    /// Points the preview at the active pane's selection (nothing while
    /// the preview is hidden, so a hidden preview never reads files).
    fn sync_preview(&self, cx: &mut Context<Self>) {
        let subject = if AppState::get(cx).settings.show_preview_pane {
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
            None
        };
        self.preview.update(cx, |p, cx| p.show(subject, cx));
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
            PreviewEvent::ExitedFullscreen => self.focus_active(window, cx),
        }
    }

    /// Shows the preview (if hidden) docked at `mode`.
    fn dock_preview(&mut self, mode: impl FnOnce(DockMode) -> DockMode, cx: &mut Context<Self>) {
        AppState::update_settings(cx, |s| {
            s.show_preview_pane = true;
            s.preview_pane_position = mode(s.dock_mode()).as_str().into();
        });
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_preview(cx);
        let pane = self.active_pane();
        // An open dialog or palette keeps the keyboard: the list behind it
        // must not take keys (it gets focus back when the dialog closes).
        if self.overlay.is_none() && self.picker.is_none() {
            // The pane's graph when it shows one: its list is not rendered then.
            pane.update(cx, |p, cx| p.focus(window, cx));
        }
        let path = pane.read(cx).state.path().to_string();
        window.set_window_title(&wire::display(&paths::window_title(
            &path,
            Some(&AppState::get(cx).home),
        )));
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
                    self.model.focus_pane(id);
                    self.close_filter(cx);
                    self.sync_preview(cx);
                }
            }
            PaneEvent::Navigated(path) => {
                // Quick Open's recent list; the sidebar's Recent ranks only
                // folders where files were opened (`4bf441b63`).
                // The Recycle Bin is not a folder to revisit (L:1893).
                let in_bin = crate::model::trash::is_location(path);
                if !in_bin {
                    AppState::update_store(cx, |s| s.add_recent(path, true));
                }
                if self.model.active_pane() == id {
                    let title = if in_bin {
                        "Recycle Bin".to_string()
                    } else {
                        wire::display(&paths::window_title(path, Some(&AppState::get(cx).home)))
                    };
                    window.set_window_title(&title);
                    self.close_filter(cx);
                }
            }
            PaneEvent::Toast(kind, message) => {
                let n = match kind {
                    ToastKind::Info => Notification::info(message.clone()),
                    ToastKind::Success => Notification::success(message.clone()),
                    ToastKind::Error => Notification::error(message.clone()),
                };
                window.push_notification(n, cx);
            }
            PaneEvent::GraphTargetsChanged => {
                if self.model.active_pane() == id {
                    self.sync_picker_targets(cx);
                }
            }
            PaneEvent::TransferToOther(sources, mode) => {
                if let Some(other) = self
                    .model
                    .other_pane(id)
                    .and_then(|o| self.panes.get(&o))
                    .cloned()
                {
                    let dest = wire::native(other.read(cx).state.path());
                    other.update(cx, |p, cx| {
                        p.transfer(sources.clone(), dest, *mode, window, cx)
                    });
                }
            }
        }
        cx.notify();
    }

    fn drop_panes(&mut self, ids: &[PaneId], cx: &App) {
        let paths: Vec<(String, ExpandedPaths)> = ids
            .iter()
            .filter_map(|id| self.panes.get(id))
            .map(|p| {
                let state = &p.read(cx).state;
                (state.path().to_string(), state.peek.expanded.clone())
            })
            .collect();
        if !paths.is_empty() {
            self.closed.push(paths);
        }
        for id in ids {
            self.panes.remove(id);
            self._pane_subs.remove(id);
        }
    }

    fn apply_closed(&mut self, closed: Closed, window: &mut Window, cx: &mut Context<Self>) {
        match closed {
            Closed::Panes(ids) => {
                self.drop_panes(&ids, cx);
                self.focus_active(window, cx);
            }
            Closed::Window(_) => window.remove_window(),
            Closed::Nothing => {}
        }
    }

    fn new_tab_at(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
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
        // A new tab takes the Miller choice of the pane it opened from; a
        // pane following Settings passes that on by having none (#1964).
        let miller = self
            .panes
            .get(&self.model.active_pane())
            .and_then(|p| p.read(cx).state.miller);
        let id = self.alloc_pane();
        let mut state = self.initial_pane_state(path, cx);
        state.miller = miller;
        if let Some(expanded) = peeks {
            state.peek = PeekSession::seeded(expanded);
        }
        self.insert_pane(id, state, window, cx);
        self.model.new_tab(id);
        self.focus_active(window, cx);
    }

    fn split(&mut self, side: Option<Side>, window: &mut Window, cx: &mut Context<Self>) {
        let source_id = self.model.active_pane();
        let source = self.active_pane();
        let side = side.unwrap_or_else(|| {
            let vp = window.viewport_size();
            Workspace::dwindle_side(f32::from(vp.width), f32::from(vp.height))
        });
        let state = PaneState::split_from(&source.read(cx).state);
        let id = self.alloc_pane();
        self.insert_pane(id, state, window, cx);
        self.model.split(source_id, id, side);
        self.focus_active(window, cx);
    }

    // ── Command routing ───────────────────────────────────────────────────

    pub fn run(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        use CommandId::*;
        match id {
            NewTab => {
                let path = self.active_pane().read(cx).state.path().to_string();
                self.new_tab_at(&path, window, cx);
            }
            CloseTab => {
                let closed = self.model.close_tab(self.model.active_index());
                self.apply_closed(closed, window, cx);
            }
            CloseSurface | ClosePane => {
                let closed = if id == ClosePane {
                    self.model.close_pane(self.model.active_pane())
                } else {
                    self.model.close_surface()
                };
                self.apply_closed(closed, window, cx);
            }
            RestoreClosedTab => {
                if let Some(paths) = self.closed.pop() {
                    let mut iter = paths.into_iter();
                    if let Some((first, peeks)) = iter.next() {
                        self.new_tab_seeded(&first, Some(peeks), window, cx);
                        for (p, peeks) in iter {
                            let id = self.alloc_pane();
                            let mut state = self.initial_pane_state(&p, cx);
                            state.peek = PeekSession::seeded(peeks);
                            self.insert_pane(id, state, window, cx);
                            self.model.split(self.model.active_pane(), id, Side::Right);
                        }
                        self.focus_active(window, cx);
                    }
                }
            }
            NextTab => {
                self.model.next_tab();
                self.focus_active(window, cx);
            }
            PrevTab => {
                self.model.prev_tab();
                self.focus_active(window, cx);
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
                }
            }
            ToggleDualPane => {
                let removed = self.model.collapse_to_active();
                if removed.is_empty() {
                    self.split(Some(Side::Right), window, cx);
                } else {
                    self.drop_panes(&removed, cx);
                    self.focus_active(window, cx);
                }
            }
            FocusNextPane => {
                if self.model.focus_next_pane() {
                    self.focus_active(window, cx);
                }
            }
            NewWindow => {
                let path = self.active_pane().read(cx).state.path().to_string();
                crate::ui::open_main_window(path, cx);
            }
            ToggleHidden => AppState::update_settings(cx, |s| s.show_hidden = !s.show_hidden),
            ToggleSidebar => AppState::update_settings(cx, |s| s.show_sidebar = !s.show_sidebar),
            ToggleAddressBar => {
                AppState::update_settings(cx, |s| s.show_address_bar = !s.show_address_bar)
            }
            ToggleStatusBar => {
                AppState::update_settings(cx, |s| s.show_status_bar = !s.show_status_bar)
            }
            TogglePreviewPane => {
                AppState::update_settings(cx, |s| s.show_preview_pane = !s.show_preview_pane);
                self.focus_active(window, cx);
            }
            TogglePreviewInfo => {
                AppState::update_settings(cx, |s| s.show_preview_info = !s.show_preview_info)
            }
            ToggleGitStatus => {
                AppState::update_settings(cx, |s| s.show_git_status = !s.show_git_status)
            }
            ToggleFolderPeek => AppState::update_settings(cx, |s| s.folder_peek = !s.folder_peek),
            ToggleMillerHideEmpty => {
                AppState::update_settings(cx, |s| s.miller_hide_empty = !s.miller_hide_empty)
            }
            ToggleFolderPeekCarets => {
                AppState::update_settings(cx, |s| s.folder_peek_carets = !s.folder_peek_carets)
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
            ToggleTheme => {
                let dark = theme::is_dark(&AppState::get(cx).settings, window);
                AppState::update_settings(cx, |s| {
                    s.theme = if dark { "light" } else { "dark" }.into()
                });
            }
            ZoomIn | ZoomOut | ZoomReset => AppState::update_settings(cx, |s| match id {
                ZoomIn => s.zoom_by(10),
                ZoomOut => s.zoom_by(-10),
                _ => s.zoom_level = 100,
            }),
            OpenSettings => self.open_overlay(OverlayKind::Settings, window, cx),
            OpenKeybindings => self.open_overlay(OverlayKind::Keybindings, window, cx),
            ShortcutCheatsheet => self.open_overlay(OverlayKind::Cheatsheet, window, cx),
            // A hidden address bar has no field to focus; an unrendered
            // input would swallow every key (`commands::available`).
            FocusAddressBar => {
                if available(id, self.availability(cx)) {
                    self.begin_address_edit(window, cx)
                }
            }
            FilterCurrentDir => self.open_filter(window, cx),
            QuickOpen => self.open_picker(PickerKind::QuickOpen, window, cx),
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
            _ => {
                let pane = self.active_pane();
                pane.update(cx, |p, cx| p.run(id, window, cx));
            }
        }
        self.sync_preview(cx);
        cx.notify();
    }

    /// What palette rows and keys are offered now.
    fn availability(&self, cx: &App) -> Availability {
        Availability {
            graph_active: self.active_pane().read(cx).graph().is_some(),
            git_graph_enabled: AppState::get(cx).settings.enable_git_graph,
            address_bar_hidden: !AppState::get(cx).settings.show_address_bar,
            peek_enabled: self.active_pane().read(cx).state.capability()
                != crate::domain::folder_peek::PeekCapability::None,
            peek_target: self
                .active_pane()
                .read(cx)
                .state
                .peek_command_target()
                .is_some(),
        }
    }

    fn open_overlay(&mut self, kind: OverlayKind, window: &mut Window, cx: &mut Context<Self>) {
        let available = self.availability(cx);
        let overlay = match kind {
            OverlayKind::Settings => Overlay::Settings(cx.new(|cx| SettingsView::new(window, cx))),
            OverlayKind::Keybindings => {
                Overlay::Keybindings(cx.new(|cx| KeybindingsView::new(window, cx)))
            }
            OverlayKind::Cheatsheet => {
                Overlay::Cheatsheet(cx.new(|cx| CheatsheetView::new(available, window, cx)))
            }
        };
        let on_event =
            |this: &mut Self, ev: &DialogEvent, window: &mut Window, cx: &mut Context<Self>| {
                this.overlay = None;
                match ev {
                    DialogEvent::Close => this.focus_active(window, cx),
                    DialogEvent::OpenKeybindings => {
                        this.open_overlay(OverlayKind::Keybindings, window, cx)
                    }
                }
                cx.notify();
            };
        let sub = match &overlay {
            Overlay::Settings(v) => cx.subscribe_in(v, window, move |this, _, ev, w, cx| {
                on_event(this, ev, w, cx)
            }),
            Overlay::Keybindings(v) => cx.subscribe_in(v, window, move |this, _, ev, w, cx| {
                on_event(this, ev, w, cx)
            }),
            Overlay::Cheatsheet(v) => cx.subscribe_in(v, window, move |this, _, ev, w, cx| {
                on_event(this, ev, w, cx)
            }),
        };
        self.picker = None;
        self.overlay = Some((overlay, sub));
        cx.notify();
    }

    pub fn navigate_active(&mut self, path: &str, cx: &mut Context<Self>) {
        let pane = self.active_pane();
        pane.update(cx, |p, cx| p.navigate(path, cx));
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
                if this.suggest_listing.request(None) {
                    this.run_suggest_listing(cx);
                }
            })
            .ok();
        }));
    }

    /// Runs the wanted listing; one started while another is in flight
    /// waits for it (`domain::coalesce`).
    fn run_suggest_listing(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.suggest_want.take() else {
            // Nothing new was wanted after all; settle the run.
            if self.suggest_listing.finish().1 {
                self.run_suggest_listing(cx);
            }
            return;
        };
        let gen = self.suggest_gen;
        let home = AppState::get(cx).home.clone();
        let (dir, prefix) = paths::split_autocomplete_input(&text, Some(&home));
        let native_dir = wire::native(&dir);
        let listing = AppState::spawn_blocking(cx, move || subfolder_names(&native_dir));
        cx.spawn(async move |this, cx| {
            let names = listing.await;
            let base = if dir.ends_with('/') {
                dir.clone()
            } else {
                format!("{dir}/")
            };
            let suggestions: Vec<String> =
                paths::filter_suggestions(names.iter().map(String::as_str), &prefix)
                    .into_iter()
                    .map(|n| format!("{base}{n}"))
                    .collect();
            this.update(cx, |this, cx| {
                if this.address.is_some() && this.suggest_gen == gen {
                    this.suggestions = suggestions;
                    this.suggestion = None;
                    cx.notify();
                }
                if this.suggest_listing.finish().1 {
                    this.run_suggest_listing(cx);
                }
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
            "tab" if n > 0 => {
                let pick = self.suggestions[self.suggestion.unwrap_or(0)].clone() + "/";
                if let Some((input, _)) = &self.address {
                    input.update(cx, |st, cx| st.set_value(pick.clone(), window, cx));
                }
                self.update_suggestions(&pick, false, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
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
        cx.notify();
    }

    fn close_filter(&mut self, cx: &mut Context<Self>) {
        if self.filter.take().is_some() {
            self.active_pane().update(cx, |p, cx| {
                p.state.close_filter();
                cx.notify();
            });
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
                    this.focus_active(window, cx);
                    window.dispatch_action(Box::new(Run(*id)), cx);
                }
                PickerEvent::RunGitTarget(action) => {
                    this.focus_active(window, cx);
                    if let Some(graph) = this.active_pane().read(cx).graph() {
                        let action = action.clone();
                        graph.update(cx, |g, cx| g.run_palette(action, cx));
                    }
                }
                PickerEvent::OpenPath { path, is_dir } => {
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
        self.overlay = None;
        self.picker = Some((picker, sub));
        cx.notify();
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    /// The title row (`TitleBar.svelte`, `window-tab-bar.css`): a 38px bar
    /// in the strip shade with the tabs on its bottom edge, the active tab
    /// cut out of the shade in the pane colour under a 2px accent edge, the
    /// new-tab button after the last tab, and (off macOS) the window
    /// controls. The bar drags the window and a double click maximizes it
    /// (gpui-component's `TitleBar`).
    fn render_title_bar(&self, tk: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draws_controls = titlebar::draws_window_controls(cfg!(target_os = "macos"));
        if !titlebar::show_tab_strip(self.model.tabs().len(), draws_controls) {
            return None;
        }
        let (tab_paths, roots): (Vec<String>, Vec<Option<String>>) = self
            .model
            .tabs()
            .iter()
            .map(|t| match self.panes.get(&t.active) {
                Some(p) => {
                    let pane = p.read(cx);
                    (
                        pane.state.path().to_string(),
                        pane.repo_root().map(str::to_string),
                    )
                }
                None => (String::new(), None),
            })
            .unzip();
        // Tabs inside a repository show its root and the folder (#471);
        // the rest disambiguate against each other (`tab-display`).
        let plain: Vec<String> = tab_paths
            .iter()
            .zip(&roots)
            .filter(|(_, r)| r.is_none())
            .map(|(p, _)| p.clone())
            .collect();
        let mut plain_titles = paths::disambiguate_titles(&plain).into_iter();
        let labels: Vec<TabLabel> = tab_paths
            .iter()
            .zip(&roots)
            .map(|(p, root)| match root {
                Some(root) => TabLabel::Git(titlebar::git_tab_label(p, root)),
                None => TabLabel::Plain {
                    title: wire::display(&plain_titles.next().unwrap_or_default()),
                    folder: paths::basename(p).to_string(),
                },
            })
            .collect();
        let active = self.model.active_index();
        let count = labels.len();
        let pane_fill = tk.c(|t| t.card.over(t.background));
        let strip = tk.c(|t| t.tab_strip_shade());
        let pill = tk.c(|t| t.control_fill_secondary.over(t.tab_strip_shade()));
        let divider = tk.c(|t| t.divider.over(t.tab_strip_shade()));
        let tabs = div()
            .id("tab-strip")
            .test_support()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_end()
            .pl(tk.px(12.))
            .gap(px(1.))
            .children(labels.into_iter().enumerate().map(|(i, label)| {
                let selected = i == active;
                // A separator sits on a tab's right edge, hidden beside the
                // active tab (`default.css`).
                let separator = !selected && i + 1 != active && i + 1 < count;
                let tip: SharedString = wire::display(&tab_paths[i]).into();
                let primary = tk.c(|t| t.text_primary);
                div()
                    .id(("tab", i))
                    .test_support()
                    .group("tab")
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(tk.px(8.))
                    .h(tk.px(30.))
                    .max_w(tk.px(220.))
                    .pl(tk.px(12.))
                    .pr(tk.px(5.))
                    .rounded_t(px(8.))
                    .border_t(px(2.))
                    .text_size(tk.px(12.))
                    .map(|d| {
                        if selected {
                            d.bg(pane_fill)
                                .border_color(tk.c(|t| t.accent))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(primary)
                        } else {
                            d.border_color(transparent_black())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tk.c(|t| t.text_secondary))
                                .hover(move |s| s.bg(pill).text_color(primary))
                        }
                    })
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    // A press on a tab selects it; it must not start a
                    // window move, and its double click must not maximize.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.model.activate_tab(i);
                        this.focus_active(w, cx);
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |this, _, w, cx| this.run_tab(TabAction::Close(i), w, cx)),
                    )
                    .child(
                        div()
                            .opacity(if selected { 1.0 } else { 0.85 })
                            .child(tab_icon(&label, tk)),
                    )
                    .child(tab_title(label, tk))
                    .child(
                        div()
                            .id(("tab-close", i))
                            .flex_none()
                            .size(tk.px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .text_color(tk.c(|t| t.text_tertiary))
                            .when(!selected, |d| {
                                d.invisible().group_hover("tab", |s| s.visible())
                            })
                            .hover(move |s| s.bg(pill).text_color(primary))
                            .tooltip(|w, cx| Tooltip::new("Close").build(w, cx))
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.run_tab(TabAction::Close(i), w, cx);
                            }))
                            .child(Icon::new(IconName::X).with_size(tk.px(12.))),
                    )
                    .when(separator, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-1.))
                                .top(tk.px(8.))
                                .bottom(tk.px(8.))
                                .w(px(1.))
                                .bg(divider)
                                .opacity(0.5),
                        )
                    })
                    .context_menu(move |menu: PopupMenu, _, _| {
                        menu.menu("Close", Box::new(TabAction::Close(i)))
                            .menu_with_disabled(
                                "Close Others",
                                Box::new(TabAction::CloseOthers(i)),
                                count == 1,
                            )
                            .menu_with_disabled(
                                "Close to the Right",
                                Box::new(TabAction::CloseRight(i)),
                                i + 1 == count,
                            )
                            .menu("Duplicate", Box::new(TabAction::Duplicate(i)))
                            .separator()
                            .menu(
                                "Reopen Closed Tab",
                                Box::new(Run(CommandId::RestoreClosedTab)),
                            )
                    })
            }))
            .child({
                let primary = tk.c(|t| t.text_primary);
                let stroke = tk.c(|t| t.surface_stroke.over(t.tab_strip_shade()));
                div()
                    .id("new-tab")
                    .test_support()
                    .flex_none()
                    .size(tk.px(30.))
                    .ml(tk.px(4.))
                    .mb(tk.px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .text_color(tk.c(|t| t.text_tertiary))
                    .hover(move |s| s.bg(pill).border_color(stroke).text_color(primary))
                    .tooltip(|w, cx| {
                        let label = match actions::shortcut(cx, CommandId::NewTab) {
                            Some(keys) => format!("New Tab ({})", display_shortcut(&keys)),
                            None => "New Tab".to_string(),
                        };
                        Tooltip::new(label).build(w, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|this, _, w, cx| {
                        cx.stop_propagation();
                        this.run(CommandId::NewTab, w, cx)
                    }))
                    .child(Icon::new(IconName::Plus).with_size(tk.px(14.)))
            });
        let bar = TitleBar::new()
            .h(tk.px(38.))
            .pl(px(0.))
            .bg(strip)
            .border_b_0()
            .text_color(tk.c(|t| t.text_secondary))
            .child(tabs);
        Some(
            div()
                .id("title-row")
                .test_support()
                .w_full()
                .flex_none()
                .child(bar)
                .into_any_element(),
        )
    }

    fn run_tab(&mut self, action: TabAction, window: &mut Window, cx: &mut Context<Self>) {
        let closed = match action {
            TabAction::Close(i) => self.model.close_tab(i),
            TabAction::CloseOthers(i) => self.model.close_other_tabs(i),
            TabAction::CloseRight(i) => self.model.close_tabs_to_right(i),
            TabAction::Duplicate(i) => {
                let pane = self.model.tabs().get(i).map(|t| t.active);
                if let Some(path) = pane
                    .and_then(|p| self.panes.get(&p))
                    .map(|p| p.read(cx).state.path().to_string())
                {
                    self.model.activate_tab(i);
                    self.new_tab_at(&path, window, cx);
                }
                Closed::Nothing
            }
        };
        self.apply_closed(closed, window, cx);
        cx.notify();
    }

    fn render_node(&self, node: &Node, key: String, tk: &Tokens, split: bool) -> AnyElement {
        match node {
            Node::Leaf(id) => {
                let active = *id == self.model.active_pane();
                let pane = self.panes[id].clone();
                div()
                    .size_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if split && active {
                        tk.c(|t| t.accent)
                    } else {
                        transparent_black()
                    })
                    .bg(tk.c(|t| t.card.over(t.background)))
                    .overflow_hidden()
                    .child(pane)
                    .into_any_element()
            }
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first_el = self.render_node(first, format!("{key}a"), tk, true);
                let second_el = self.render_node(second, format!("{key}b"), tk, true);
                let total = 1000.0;
                let group = match axis {
                    Axis::Row => h_resizable(SharedString::from(format!("split-{key}"))),
                    Axis::Column => v_resizable(SharedString::from(format!("split-{key}"))),
                };
                group
                    .child(resizable_panel().size(px(total * ratio)).child(first_el))
                    .child(
                        resizable_panel()
                            .size(px(total * (1.0 - ratio)))
                            .child(second_el),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_nav_bar(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.active_pane();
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
        let button = |id: &'static str,
                      icon: IconName,
                      enabled: bool,
                      tip: String,
                      cmd: CommandId,
                      cx: &mut Context<Self>| {
            let hover = tk.c(|t| t.hover);
            // `.nav-btn`: 28px square, 8px radius.
            div()
                .id(id)
                .test_support()
                .flex_none()
                .size(tk.px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .text_color(tk.c(|t| t.text_primary))
                .when(enabled, move |d| {
                    d.hover(move |s| s.bg(hover)).cursor_pointer()
                })
                .opacity(if enabled { 1.0 } else { 0.4 })
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if enabled {
                        this.run(cmd, w, cx);
                    }
                }))
                .child(Icon::new(icon).with_size(tk.px(16.)))
        };
        // Tooltips name the effective (possibly rebound) shortcut.
        let tip = |label: &str, id: CommandId, cx: &App| match actions::shortcut(cx, id) {
            Some(keys) => format!("{label} ({})", display_shortcut(&keys)),
            None => label.to_string(),
        };
        let back_tip = tip("Back", CommandId::GoBack, cx);
        let fwd_tip = tip("Forward", CommandId::GoForward, cx);
        let up_tip = tip("Up", CommandId::GoUp, cx);
        let refresh_tip = tip("Refresh", CommandId::Refresh, cx);
        let shown = AppState::get(cx).settings.nav_bar_buttons;
        let center: AnyElement = if let Some((input, _)) = &self.filter {
            div()
                .flex_1()
                .flex()
                .items_center()
                .gap_2()
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" {
                        this.close_filter(cx);
                        this.focus_active(w, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Icon::new(IconName::Search).with_size(tk.px(14.)))
                .child(Input::new(input).small().cleanable(true))
                .into_any_element()
        } else if let Some((input, _)) = &self.address {
            div()
                .flex_1()
                .relative()
                .capture_key_down(cx.listener(Self::address_key))
                .child(Input::new(input).small().cleanable(false))
                .when(!self.suggestions.is_empty(), |d| {
                    d.child(deferred(
                        anchored().snap_to_window_with_margin(px(8.)).child(
                            div()
                                .mt(tk.px(32.))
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
                                        .px(tk.px(8.))
                                        .py(tk.px(4.))
                                        .rounded(px(4.))
                                        .text_size(tk.px(13.))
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
                    ))
                })
                .into_any_element()
        } else {
            let (anchor, crumbs) = paths::breadcrumbs(&path, Some(&home));
            let widths: Vec<f32> = crumbs
                .iter()
                .map(|c| (c.label.chars().count() as f32 * 7.5 + 32.0) * tk.scale)
                .collect();
            // Reserve the anchor icon; the rest is the measured strip.
            let shown = paths::truncate_crumbs(&widths, self.crumb_width.get() - 40.0);
            let measured = self.crumb_width.clone();
            let hover = tk.c(|t| t.hover);
            // `.breadcrumb-item`: 13px medium, 3px/8px, 8px radius; the
            // current folder semibold in the accent.
            let crumb = |id: String,
                         label: String,
                         target: String,
                         current: bool,
                         cx: &mut Context<Self>| {
                div()
                    .id(SharedString::from(id))
                    .test_support()
                    .px(tk.px(8.))
                    .py(tk.px(3.))
                    .rounded(px(8.))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .map(|d| {
                        if current {
                            d.font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.accent))
                        } else {
                            d.font_weight(FontWeight::MEDIUM)
                        }
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.navigate_active(&target, cx);
                        this.focus_active(w, cx);
                    }))
                    .child(label)
            };
            let anchor_icon = if anchor.label == "~" {
                IconName::House
            } else {
                IconName::HardDrive
            };
            let anchor_target = anchor.path.clone();
            let last = crumbs.len().saturating_sub(1);
            // `.breadcrumbs-container`: a 30px pill with the address-bar
            // fill, stroke and inset top highlight.
            let pill_hover = tk.c(|t| t.address_bar_hover);
            let stroke_hover = tk.c(|t| t.address_bar_stroke_hover);
            div()
                .id("breadcrumbs")
                .test_support()
                .flex_1()
                .min_w_0()
                .h(tk.px(30.))
                .px(tk.px(6.))
                .rounded_full()
                .bg(tk.c(|t| t.address_bar))
                .border_1()
                .border_color(tk.c(|t| t.address_bar_stroke))
                .hover(move |s| s.bg(pill_hover).border_color(stroke_hover))
                .flex()
                .items_center()
                .text_size(tk.px(13.))
                .text_color(tk.c(|t| t.text_primary))
                .overflow_hidden()
                .cursor_text()
                .relative()
                .child(
                    canvas(
                        move |bounds, window, _| {
                            let width = f32::from(bounds.size.width);
                            if measured.replace(width) != width {
                                window.refresh();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .on_click(cx.listener(|this, _, w, cx| this.begin_address_edit(w, cx)))
                .child(
                    div()
                        .id("crumb-anchor")
                        .flex_none()
                        .px(tk.px(4.))
                        .py(tk.px(3.))
                        .rounded(px(8.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.navigate_active(&anchor_target, cx);
                            this.focus_active(w, cx);
                        }))
                        .child(Icon::new(anchor_icon).with_size(tk.px(16.))),
                )
                .children(shown.into_iter().map(|slot| {
                    match slot {
                        None => div().px_1().child("\u{2026}").into_any_element(),
                        Some(i) => div()
                            .flex()
                            .items_center()
                            .child(
                                div().px(tk.px(2.)).py(tk.px(4.)).child(
                                    Icon::new(IconName::ChevronRight)
                                        .with_size(tk.px(12.))
                                        .text_color(tk.c(|t| t.text_tertiary)),
                                ),
                            )
                            .child(crumb(
                                format!("crumb-{i}"),
                                wire::display(&crumbs[i].label),
                                crumbs[i].path.clone(),
                                i == last,
                                cx,
                            ))
                            .into_any_element(),
                    }
                }))
                .into_any_element()
        };
        div()
            .id("nav-bar")
            .flex()
            .flex_none()
            .items_center()
            // `.navigation-bar`: 40px, 4px/10px padding, 6px gap, a divider
            // under it; the default layout shares the pane surface.
            .gap(tk.px(6.))
            .h(tk.px(40.))
            .px(tk.px(10.))
            .py(tk.px(4.))
            .bg(tk.c(|t| t.card.over(t.background)))
            .border_b_1()
            .border_color(tk.c(|t| t.divider.over(t.background)))
            .when(shown.back, |d| {
                d.child(button(
                    "back",
                    IconName::ArrowLeft,
                    can_back,
                    back_tip,
                    CommandId::GoBack,
                    cx,
                ))
            })
            .when(shown.forward, |d| {
                d.child(button(
                    "forward",
                    IconName::ArrowRight,
                    can_fwd,
                    fwd_tip,
                    CommandId::GoForward,
                    cx,
                ))
            })
            .when(shown.up, |d| {
                d.child(button(
                    "up",
                    IconName::ArrowUp,
                    can_up,
                    up_tip,
                    CommandId::GoUp,
                    cx,
                ))
            })
            .when(shown.refresh, |d| {
                d.child(button(
                    "refresh",
                    IconName::RefreshCw,
                    true,
                    refresh_tip,
                    CommandId::Refresh,
                    cx,
                ))
            })
            .child(center)
            .into_any_element()
    }

    fn render_status(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.active_pane();
        let view = pane.read(cx);
        let s = &view.state;
        let (listed, chosen) = if view.in_bin() {
            view.bin_counts()
        } else {
            (s.listing_counts(), s.selection_counts())
        };
        let listing = listing_summary(&listed);
        let selected = selection_summary(&chosen);
        let path = s.path().to_string();
        div()
            .id("status-bar")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            // `.status-bar`: 28px, 16px insets, 11px secondary text.
            .h(tk.px(28.))
            .px(tk.px(16.))
            .gap(tk.px(16.))
            .text_size(tk.px(11.))
            .text_color(tk.c(|t| t.text_secondary))
            .bg(tk.c(|t| t.card_secondary.over(t.background)))
            .border_t_1()
            .border_color(tk.c(|t| t.divider.over(t.background)))
            .child(
                div()
                    .flex()
                    .gap(tk.px(8.))
                    .child(div().child(listing.clone().test_text(listing)))
                    .flex_none()
                    .whitespace_nowrap()
                    .children(selected.map(|sel| {
                        div()
                            .flex()
                            .gap(tk.px(8.))
                            .child(
                                div()
                                    .text_color(tk.c(|t| t.text_tertiary))
                                    .opacity(0.5)
                                    .child("|"),
                            )
                            .child(div().text_color(tk.c(|t| t.accent)).child(sel))
                    })),
            )
            // The path keeps its tail: it truncates at the start
            // (`direction: rtl` in the WebView).
            .child(
                div()
                    .id("status-path")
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
                            .child(wire::display(&path)),
                    ),
            )
            .into_any_element()
    }
}

impl WorkspaceView {
    /// The file area with the preview docked at its edge. While the preview
    /// is fullscreen its slot stays as an empty spacer, so the panes keep
    /// their size, and the preview itself is returned for the overlay.
    fn render_preview_dock(
        &self,
        files: AnyElement,
        settings: &Settings,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<Entity<PreviewView>>) {
        if !settings.show_preview_pane {
            return (
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(files)
                    .into_any_element(),
                None,
            );
        }
        let position = preview::dock_position(settings, window);
        let (size, fullscreen) = {
            let p = self.preview.read(cx);
            (
                tk.px(preview::current_dock_size(p, settings, position)),
                p.is_fullscreen(),
            )
        };
        // A top or bottom dock keeps its preferred height but yields to the
        // file list's 120px floor in a short window (`min(preferred,
        // max(4px, 100% - 120px))`, #699): it shrinks in the flex layout, so
        // nothing feeds back into the saved height.
        let slot = div()
            .id("preview-dock")
            .test_support()
            .map(|d| {
                if position.is_vertical() {
                    d.h(size).w_full().flex_shrink(1.).min_h(tk.px(4.))
                } else {
                    d.flex_none().w(size).h_full()
                }
            })
            .when(!fullscreen, |d| d.child(self.preview.clone()));
        let files = if position.is_vertical() {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h(tk.px(VERTICAL_DOCK_FILE_FLOOR))
                .child(files)
                .into_any_element()
        } else {
            files
        };
        let row = div().flex().flex_1().min_h_0().min_w_0();
        let body = match position {
            DockPosition::Right => row.child(files).child(slot),
            DockPosition::Bottom => row.flex_col().child(files).child(slot),
            DockPosition::Top => row.flex_col().child(slot).child(files),
        };
        (
            body.into_any_element(),
            fullscreen.then(|| self.preview.clone()),
        )
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A tab's label: inside a repository, its root and the folder; otherwise
/// the (disambiguated) folder name.
enum TabLabel {
    Git(titlebar::GitTabLabel),
    Plain { title: String, folder: String },
}

/// `TabIcon.svelte`: the branch glyph inside a repository, a special
/// folder's pack icon (#1499), else the accent folder.
fn tab_icon(label: &TabLabel, tk: &Tokens) -> AnyElement {
    let size = f32::from(tk.px(16.));
    match label {
        TabLabel::Git(_) => {
            icons::artwork_image(icons::glyph("git-branch", tk.t.accent), size).into_any_element()
        }
        TabLabel::Plain { folder, .. }
            if crate::domain::special_folders::special_folder_kind(folder).is_some() =>
        {
            icons::entry_icon(tk, folder, true, false, false, 16.).into_any_element()
        }
        TabLabel::Plain { .. } => {
            icons::artwork_image(icons::glyph("tab-folder", tk.t.accent), size).into_any_element()
        }
    }
}

/// `.tab-title`: the repository name (dimmed, first to ellipsize), "›",
/// then the folder; or the plain title.
fn tab_title(label: TabLabel, tk: &Tokens) -> Div {
    let title = div()
        .flex_1()
        .min_w_0()
        .max_w(tk.px(150.))
        .flex()
        .items_baseline()
        .gap(tk.px(3.))
        .overflow_hidden()
        .whitespace_nowrap();
    match label {
        TabLabel::Plain { title: text, .. } => title.child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(text.clone().test_text(text)),
        ),
        TabLabel::Git(git) => title
            .when_some(git.repo, |d, repo| {
                d.child(
                    div()
                        .flex_shrink(999.)
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .opacity(0.6)
                        .child(repo.clone().test_text(repo)),
                )
                .child(div().flex_none().opacity(0.5).child("\u{203a}"))
            })
            .child(
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .overflow_hidden()
                    .child(git.name.clone().test_text(git.name)),
            ),
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        window.set_rem_size(tk.px(16.));
        let settings = AppState::get(cx).settings.clone();
        let tab = self.model.active_tab().clone();
        let split = tab.panes().len() > 1;
        let tree = self.render_node(&tab.root, "r".into(), &tk, split);
        let sidebar_el = settings
            .show_sidebar
            .then(|| sidebar::render(self, &tk, cx));
        let nav = settings
            .show_address_bar
            .then(|| self.render_nav_bar(&tk, cx));
        let status = settings
            .show_status_bar
            .then(|| self.render_status(&tk, cx));
        let tabs = self.render_title_bar(&tk, cx);
        let picker = self.picker.as_ref().map(|(p, _)| p.clone());
        let overlay = self.overlay.as_ref().map(|(o, _)| o.view());
        let files = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p(tk.px(4.))
            .child(tree)
            .into_any_element();
        let (body, fullscreen) = self.render_preview_dock(files, &settings, &tk, window, cx);
        // GPUI clips to rectangles, so the root rounds itself to the
        // client-side frame's corners (zero when tiled or server-decorated).
        let radii = gpui_kit::component::window_corner_radii(window, cx);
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
            .bg(tk.c(|t| t.background))
            .text_color(tk.c(|t| t.text_primary))
            .font_family(theme::UI_FONT)
            .on_action(cx.listener(|this, a: &Run, w, cx| this.run(a.0, w, cx)))
            .on_action(cx.listener(|this, a: &TabAction, w, cx| this.run_tab(a.clone(), w, cx)))
            .on_action(cx.listener(|this, a: &NavigateTo, w, cx| {
                this.navigate_active(&a.0, cx);
                this.focus_active(w, cx);
            }))
            .children(tabs)
            .child(
                div().flex().flex_1().min_h_0().children(sidebar_el).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .children(nav)
                        .child(body),
                ),
            )
            .children(status)
            .children(
                fullscreen.map(|p| deferred(div().absolute().inset_0().child(p)).with_priority(1)),
            )
            .children(
                picker.map(|p| deferred(div().absolute().inset_0().child(p)).with_priority(1)),
            )
            .children(
                overlay.map(|o| deferred(div().absolute().inset_0().child(o)).with_priority(2)),
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayKind {
    Settings,
    Keybindings,
    Cheatsheet,
}
