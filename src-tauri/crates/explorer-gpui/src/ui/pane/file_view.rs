//! A plugin's file view in the pane (ADR 0035): keeps the backend session,
//! draws the grid with its groups' tiles and connectors, and turns presses
//! into selection (the pane's own) and into the view's events. The layout
//! is `domain::file_view`'s; what is shown is the backend's.

use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use explorer_platform::installed_plugins::file_view as protocol;
use explorer_platform::installed_plugins::file_view::{
    FileAction, FileGroup, FileItem, FileReference, FileVersion, FileViewEvent, FileViewReply,
    FileViewUpdate, PlaceKind,
};
use explorer_platform::installed_plugins::ui_protocol::UiEffect;
use gpui_kit::assets::IconName;
use gpui_kit::base::{ElementExt as _, TestTextExt as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Serialize;
use serde_json::Value;

use super::tiles::{row_edges, GRID_TOP, GRID_X};
use super::{PaneEvent, PaneView, RowTexts};
use crate::domain::file_view::{Cell, ItemSizes, Layout, Move, Rect, Row, Sizes, Spots};
use crate::domain::file_view::{ITEM_BORDER, ITEM_HINT, ITEM_LABEL, ITEM_PAD};
use crate::domain::linked_tiles::{Band, EndAt, Net, ARROW_LENGTH, ARROW_WIDTH};
use crate::domain::menu::{MenuEntry, MenuItem};
use crate::domain::navigation::{NavKey, NavModifiers};
use crate::domain::selection::{ClickModifiers, SelectionChange, VisibleRows as _};
use crate::domain::thumbnails::{self, ThumbForm, ThumbKey, TileSize};
use crate::domain::tile_grid;
use crate::domain::toast::ToastKind;
use crate::model::file_view::FileView;
use crate::ui::app_state::AppState;
use crate::ui::menus::{FileMenu, MenuCommand};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// How long the pane stays blank for a view that has not answered: longer,
/// and the pane's own view shows meanwhile.
pub(super) const REFRESH: FileViewEvent = FileViewEvent::Refresh;
const HOLD: Duration = Duration::from_millis(400);
/// Drawn beyond the viewport, each way.
const OVERSCAN: f32 = 200.0;
/// References drawn on a tile before "+n".
const REFERENCES: usize = 3;
const REFERENCE: f32 = 24.0;
const CORNER: f32 = 6.0;
const LINE: f32 = 1.35;
const LINE_LIT: f32 = 2.3;

/// An action on a loose tile, chosen from its menu.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct FileViewAct {
    pub group: String,
    pub item: String,
    pub action: String,
}

/// Opens a file the view shows from outside the folder.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct OpenLoose(pub String);

/// Goes to the folder such a file is in.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct ShowLoose(pub String);

/// A group's id and the id of an item in it.
type ItemKey = (String, String);

#[derive(Default)]
pub(super) struct PaneFileView {
    scroll: ScrollHandle,
    /// Blank until this ends or the view answers.
    hold: Option<Task<()>>,
    /// Events not sent yet: one is in flight at a time, so the backend sees
    /// them in order.
    outbox: VecDeque<FileViewEvent>,
    sending: bool,
    /// The backend has not answered `open` yet. A view left before it has is
    /// closed when it does, so the close never overtakes the open.
    opening: bool,
    /// The plugin registry last looked at (`Host::revision`).
    plugins_seen: u64,
    /// The group and item whose tile the press under way is on, when that is
    /// not a grid cell: two tiles can show one path.
    pressed_item: Option<ItemKey>,
    /// The tile last pressed, and whether it alone was selected before.
    pressed: Option<(String, Option<ItemKey>, bool)>,
    /// The items the last change added, which fade in.
    arrived: Option<(Rc<HashSet<String>>, Instant)>,
    /// Items whose references are all shown.
    unfolded: HashSet<String>,
    /// A selection the view has been asked to reveal.
    revealed: Option<String>,
    /// The user just asked for the view here, so say when there is none.
    asked: bool,
}

/// Tells the backend that `session` is over.
fn close_session(client: String, package: String, session: String, cx: &mut App) {
    let call = AppState::get(cx).packages.invoke(
        client,
        package,
        protocol::CLOSE.into(),
        serde_json::json!({ "sessionId": session }),
    );
    cx.background_executor()
        .spawn(async move {
            let _ = call.await;
        })
        .detach();
}

impl PaneView {
    // ── Session ───────────────────────────────────────────────────────────

    /// Chooses the plugin view `id` for this pane, or its own views.
    pub fn choose_file_view(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.state.file_view_choice == id {
            return;
        }
        self.files.asked = id.is_some();
        self.state.file_view_choice = id;
        self.sync_file_view(cx);
        self.sync_peek(cx);
        cx.emit(PaneEvent::FileViewChosen);
        cx.notify();
    }

    /// The command that shows or leaves plugin view `id`.
    pub fn toggle_file_view(&mut self, id: String, cx: &mut Context<Self>) {
        let on = self.state.file_view_choice.as_ref() == Some(&id);
        self.choose_file_view((!on).then_some(id), cx);
    }

    /// Whether the folder shown can have a file view: one on this computer.
    pub fn can_have_file_view(&self) -> bool {
        self.state.picking().is_none()
            && (self.state.drawn_folder()).is_some_and(|p| !p.is_empty() && !p.contains("://"))
    }

    /// Starts, keeps or ends the backend session, so there is one exactly
    /// while a view is chosen that this folder can have.
    pub(crate) fn sync_file_view(&mut self, cx: &mut Context<Self>) {
        let path = self.state.drawn_folder().unwrap_or_default().to_string();
        let wanted = self
            .state
            .file_view_choice
            .as_deref()
            .filter(|_| self.can_have_file_view())
            .and_then(|id| crate::ui::plugins::find_file_view(id, cx));
        let current = self.state.file_view.as_ref();
        if let (Some((package, version, decl)), Some(view)) = (&wanted, current) {
            if (&view.package_id, &view.package_version) == (package, version)
                && view.view_id == decl.id
                && view.directory == path
            {
                return;
            }
        }
        self.end_file_view(cx);
        let Some((package, version, decl)) = wanted else {
            return;
        };
        let view = FileView::new(
            crate::ui::plugin_surface::next_session_id(),
            package,
            version,
            decl.id,
            decl.title,
            path.clone(),
        );
        let open = protocol::FileViewOpen {
            surface_id: decl.surface_id,
            session_id: view.session.clone(),
            directory: path,
        };
        let weak = cx.entity().downgrade();
        cx.global_mut::<AppState>()
            .plugins
            .file_views
            .insert(view.session.clone(), weak);
        self.state.set_file_view(Some(view));
        self.files.scroll.set_offset(point(px(0.), px(0.)));
        let timer = cx.background_executor().timer(HOLD);
        self.files.hold = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.files.hold = None;
                cx.notify();
            });
        }));
        self.files.opening = true;
        self.call_file_view(protocol::OPEN, open, cx);
    }

    /// Follows the plugins: a view starts when its package arrives (a window
    /// restored before the packages are listed), starts again when that is
    /// updated, and ends when it is disabled.
    pub(super) fn follow_plugins(&mut self, cx: &mut Context<Self>) {
        let revision = AppState::get(cx).plugins.revision();
        if std::mem::replace(&mut self.files.plugins_seen, revision) != revision {
            let before = self.file_session().map(str::to_string);
            self.sync_file_view(cx);
            if self.file_session() != before.as_deref() {
                self.sync_peek(cx);
                cx.notify();
            }
        }
    }

    /// Forgets the view and tells its backend.
    pub(crate) fn end_file_view(&mut self, cx: &mut App) {
        let Some(view) = self.state.file_view.take() else {
            return;
        };
        let opening = self.files.opening;
        self.files = PaneFileView {
            scroll: self.files.scroll.clone(),
            asked: self.files.asked,
            plugins_seen: self.files.plugins_seen,
            ..Default::default()
        };
        self.state.set_file_view(None);
        if !cx.has_global::<AppState>() {
            return;
        }
        cx.global_mut::<AppState>()
            .plugins
            .file_views
            .remove(&view.session);
        if !opening {
            close_session(self.client.to_string(), view.package_id, view.session, cx);
        }
    }

    pub(crate) fn send_file_event(&mut self, event: FileViewEvent, cx: &mut Context<Self>) {
        let refresh = event == FileViewEvent::Refresh;
        if self.state.file_view.is_none() || refresh && self.files.outbox.contains(&event) {
            return;
        }
        self.files.outbox.push_back(event);
        self.send_next_file_event(cx);
    }

    fn send_next_file_event(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self
            .state
            .file_view
            .as_ref()
            .filter(|_| !self.files.sending)
        else {
            return;
        };
        let Some(event) = self.files.outbox.pop_front() else {
            return;
        };
        let request = protocol::FileViewEventRequest {
            session_id: view.session.clone(),
            event,
        };
        self.call_file_view(protocol::EVENT, request, cx);
    }

    fn call_file_view(&mut self, method: &str, params: impl Serialize, cx: &mut Context<Self>) {
        let Some(view) = &self.state.file_view else {
            return;
        };
        self.files.sending = true;
        let (package, session) = (view.package_id.clone(), view.session.clone());
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        let call = AppState::get(cx).packages.invoke(
            self.client.to_string(),
            package.clone(),
            method.into(),
            params,
        );
        let opening = method == protocol::OPEN;
        let client = self.client.to_string();
        cx.spawn(async move |this, cx| {
            let reply = call.await.and_then(|raw| {
                let reply: FileViewReply = serde_json::from_value(raw)
                    .map_err(|e| format!("malformed file view reply ({e})"))?;
                reply.validate().map_err(|e| e.to_string())?;
                Ok(reply)
            });
            let current =
                this.read_with(cx, |this, _| this.file_session() == Some(session.as_str()));
            if !current.unwrap_or(false) {
                if opening {
                    cx.update(|cx| close_session(client, package, session, cx));
                }
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.files.sending = false;
                this.files.opening = false;
                match reply {
                    Ok(reply) => this.file_view_effects(package, reply.effects, cx),
                    Err(error) => {
                        cx.emit(PaneEvent::Toast(ToastKind::Error, error));
                        // The backend no longer knows this session (it was
                        // restarted, say): start again, unless it will not
                        // start at all.
                        this.end_file_view(cx);
                        if !opening {
                            this.sync_file_view(cx);
                        }
                        cx.notify();
                        return;
                    }
                }
                this.send_next_file_event(cx);
            });
        })
        .detach();
    }

    fn file_session(&self) -> Option<&str> {
        self.state.file_view.as_ref().map(|v| v.session.as_str())
    }

    fn file_view_effects(
        &mut self,
        package: String,
        effects: Vec<UiEffect>,
        cx: &mut Context<Self>,
    ) {
        let (picks, effects): (Vec<_>, Vec<_>) = effects
            .into_iter()
            .partition(|e| matches!(e, UiEffect::PickSaveFile { .. }));
        for pick in picks {
            if let UiEffect::PickSaveFile {
                group,
                item,
                action,
                directory,
                filename,
            } = pick
            {
                let request = crate::ui::preview::video::save_request(directory, &filename);
                let Ok((picked, _)) = crate::ui::open_file_picker(request, None, cx) else {
                    continue;
                };
                let session = self.file_session().map(str::to_string);
                cx.spawn(async move |this, cx| {
                    let Ok(Some(paths)) = picked.await else {
                        return;
                    };
                    let Some(target) = paths.into_iter().next() else {
                        return;
                    };
                    let _ = this.update(cx, |this, cx| {
                        if this.file_session() != session.as_deref() {
                            let gone = "Nothing was saved: the view it was in has closed.";
                            return cx.emit(PaneEvent::Toast(ToastKind::Error, gone.into()));
                        }
                        let event = FileViewEvent::Act {
                            group,
                            item,
                            action,
                            target: Some(target),
                        };
                        this.send_file_event(event, cx)
                    });
                })
                .detach();
            }
        }
        if !effects.is_empty() {
            cx.emit(PaneEvent::PluginEffects(package, effects));
        }
    }

    /// Takes a `plugin:file-view-update` for this pane's session.
    pub(crate) fn apply_file_view_update(
        &mut self,
        update: FileViewUpdate,
        cx: &mut Context<Self>,
    ) {
        if self.file_session() != Some(update.session_id.as_str()) {
            return;
        }
        if let Err(error) = update.validate() {
            cx.emit(PaneEvent::Toast(ToastKind::Error, error.to_string()));
            return self.end_file_view(cx);
        }
        if let Some(error) = &update.error {
            cx.emit(PaneEvent::Toast(ToastKind::Error, error.clone()));
        }
        let Some(view) = self.state.file_view.as_mut() else {
            return;
        };
        let was_shown = view.loaded;
        let before: HashSet<String> = view.groups.item_ids().map(str::to_string).collect();
        let places = view.groups.paths();
        match view.receive(update) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                cx.emit(PaneEvent::Toast(ToastKind::Error, error));
                self.end_file_view(cx);
                return cx.notify();
            }
        }
        // An image saved or renamed stays selected where it went.
        for (id, path) in view.groups.paths() {
            if let Some(old) = places.get(&id).filter(|old| **old != path) {
                self.state.selection.follow(old, &path);
            }
        }
        let added: HashSet<String> = view
            .groups
            .item_ids()
            .filter(|id| !before.contains(*id))
            .map(str::to_string)
            .collect();
        self.files.unfolded.retain(|id| view.groups.has_item(id));
        let (view_is_empty, title) = (view.groups.is_empty(), view.title.clone());
        self.files.arrived = (was_shown && !added.is_empty())
            .then(|| (Rc::new(added), cx.background_executor().now()));
        self.files.hold = None;
        self.state.drop_unshown_picks();
        if std::mem::take(&mut self.files.asked) && view_is_empty {
            cx.emit(PaneEvent::Toast(
                ToastKind::Info,
                format!("{title} has nothing to show in this folder."),
            ));
        }
        self.sync_peek(cx);
        self.reveal_selected_member(cx);
        cx.notify();
    }

    /// A listed file selected by something else (a search, a saved image, a
    /// rename) can be inside a closed group: asks the view to open it.
    pub(super) fn reveal_selected_member(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.state.file_view.as_ref().filter(|v| v.loaded) else {
            return;
        };
        let selected = (self.state.selection.count() == 1)
            .then(|| self.state.selection.iter().next().map(str::to_string))
            .flatten();
        if selected == self.files.revealed {
            return;
        }
        let hidden = selected
            .as_deref()
            .is_some_and(|p| view.groups.hides(p) && self.state.position_of(p).is_some());
        self.files.revealed = selected.clone();
        if let Some(path) = selected.filter(|_| hidden) {
            self.send_file_event(FileViewEvent::Reveal { paths: vec![path] }, cx);
        }
    }

    // ── Layout ────────────────────────────────────────────────────────────

    /// Whether the pane is blank while its view gets ready.
    pub(super) fn holds_for_file_view(&self) -> bool {
        self.files.hold.is_some()
            && (self.state.file_view.as_ref())
                .is_some_and(|v| !v.loaded && self.state.drawn_folder() == Some(&v.directory))
    }

    /// The view's sizes in this frame. The grid is the Tiles view's own.
    fn file_view_sizes(&self, gutter: f32) -> Sizes {
        let layout = self.state.tile_layout;
        let columns = self.tile_columns();
        let width = self.design_viewport().0 - gutter;
        Sizes {
            columns,
            width,
            pad_x: GRID_X,
            pad_y: GRID_TOP,
            gap: layout.gap,
            cell_width: tile_grid::track(width - 2.0 * GRID_X, columns, layout.gap),
            cell_height: layout.box_height(),
            pitch: layout.row_pitch(),
            item: ItemSizes::of(layout.min_width, width),
        }
    }

    fn file_layout(&mut self) -> Option<(Rc<Layout>, Sizes)> {
        let sizes = self.file_view_sizes(self.gutter);
        // The scrollbar's strip comes out of the grid only when it scrolls;
        // whether it does is known from the wider layout's rows alone.
        let layout = self.state.file_view_layout(&sizes)?;
        Some((layout, sizes))
    }

    fn file_scroll_top(&self) -> f32 {
        -(self.files.scroll.offset().y.to_f64() as f32) / self.zoom.max(0.01)
    }

    fn set_file_scroll_top(&self, top: f32) {
        self.files
            .scroll
            .set_offset(point(px(0.), px(-top.max(0.0) * self.zoom)));
    }

    /// The layout as last drawn.
    fn drawn_file_layout(&self) -> Option<Rc<Layout>> {
        (self.state.shows_file_view())
            .then(|| self.state.file_view.as_ref()?.layout().cloned())
            .flatten()
    }

    /// Scrolls so the selection's cursor shows.
    pub(super) fn reveal_file_tile(&mut self) {
        let Some(layout) = self.drawn_file_layout() else {
            return;
        };
        let cursor = self.state.selection.cursor();
        if let Some(rect) = cursor.and_then(|c| layout.spots().rect(c)) {
            self.reveal_file_rect(rect);
        }
    }

    fn reveal_file_rect(&self, rect: Rect) {
        let (top, view) = (self.file_scroll_top(), self.clear_height());
        self.set_file_scroll_top(reveal_top(top, view, rect.y, rect.y + rect.height));
    }

    // ── Keyboard ──────────────────────────────────────────────────────────

    /// Moves among the files the view shows.
    pub(super) fn file_view_nav(
        &mut self,
        key: NavKey,
        mods: NavModifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(layout) = self.drawn_file_layout().filter(|_| !mods.alt) else {
            return false;
        };
        if let Some(next) = self.step_spots(layout.spots(), key, mods) {
            self.files.revealed = Some(layout.spots().path(next));
            self.reveal_file_tile();
            cx.notify();
        }
        true
    }

    /// Moves the cursor among `spots`, selecting as the modifiers say;
    /// returns where it went.
    pub(super) fn step_spots(
        &mut self,
        spots: &Spots,
        key: NavKey,
        mods: NavModifiers,
    ) -> Option<usize> {
        let step = match key {
            NavKey::Up => Move::Up,
            NavKey::Down => Move::Down,
            NavKey::Left => Move::Left,
            NavKey::Right => Move::Right,
            NavKey::Home => Move::Home,
            NavKey::End => Move::End,
            NavKey::PageUp => Move::PageUp,
            NavKey::PageDown => Move::PageDown,
        };
        let cursor = self
            .state
            .selection
            .cursor()
            .and_then(|c| spots.index_of(c));
        let next = spots.step(step, cursor, self.design_viewport().1)?;
        let change = if mods.shift {
            SelectionChange::Extend
        } else if mods.ctrl {
            SelectionChange::Preserve
        } else {
            SelectionChange::Replace
        };
        self.state.selection.move_to(spots, next, change);
        Some(next)
    }

    // ── Pointer ───────────────────────────────────────────────────────────

    /// A press on a tile: the pane's selection rules over the files in the
    /// view's order. A plain click acts on the tile when it is released.
    pub(super) fn file_tile_press(
        &mut self,
        path: &str,
        e: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.drawn_file_layout() else {
            return;
        };
        let spots = layout.spots();
        let Some(at) = spots.index_of(path) else {
            return;
        };
        let item = self.files.pressed_item.take();
        let selection = &mut self.state.selection;
        let selected = selection.is_selected(path);
        self.files.revealed = Some(path.to_string());
        if e.button == MouseButton::Right {
            if !selected {
                selection.select_only(path.to_string());
            }
            return cx.notify();
        }
        let mods = ClickModifiers {
            toggle: e.modifiers.control || e.modifiers.platform,
            range: e.modifiers.shift,
        };
        let plain = !mods.toggle && !mods.range;
        if plain && e.click_count >= 2 {
            self.files.pressed = None;
            return self.open_file_tile(path, item, cx);
        }
        self.files.pressed =
            plain.then(|| (path.to_string(), item, selected && selection.count() == 1));
        if !(plain && selected && selection.count() > 1) {
            selection.click(spots, at, mods);
        }
        cx.notify();
    }

    /// A completed plain click: a tile just selected shows what was made
    /// from it; one that was the selection already is flipped.
    pub(super) fn file_tile_click(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some((_, item, again)) = self.files.pressed.take().filter(|(p, ..)| p == path) else {
            return;
        };
        if self.state.selection.count() > 1 {
            // The press kept a larger selection for a drag that never came.
            self.state.selection.select_only(path.to_string());
            return cx.notify();
        }
        self.press_file_tile(path, item, again, cx);
    }

    /// Flips the tile under the cursor, as a second click on it does.
    pub(super) fn flip_file_tile(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.state.selection.cursor().map(str::to_string) {
            self.press_file_tile(&path, None, true, cx);
        }
    }

    fn press_file_tile(
        &mut self,
        path: &str,
        item: Option<ItemKey>,
        again: bool,
        cx: &mut Context<Self>,
    ) {
        let view = self.state.file_view.as_ref();
        let Some((group, item)) = view.and_then(|v| v.groups.tile(path, item.as_ref())) else {
            return;
        };
        let event = match item.filter(|i| i.id != group.id) {
            None if again || !group.open => FileViewEvent::OpenGroup {
                group: group.id.clone(),
                open: !group.open,
            },
            None => return,
            Some(item) if again && item.expanded.is_none() => return,
            Some(item) if again => FileViewEvent::Toggle {
                group: group.id.clone(),
                item: item.id.clone(),
            },
            Some(item) => FileViewEvent::Expand {
                group: group.id.clone(),
                item: item.id.clone(),
            },
        };
        self.send_file_event(event, cx);
    }

    /// Enter or a double-click. A tile that opens and closes keeps its double
    /// clicks for that, as two clicks are.
    fn open_file_tile(&mut self, path: &str, item: Option<ItemKey>, cx: &mut Context<Self>) {
        let toggles = self
            .state
            .file_view
            .as_ref()
            .and_then(|v| v.groups.tile(path, item.as_ref()).map(|found| (v, found)))
            .filter(|(_, (_, item))| item.is_none_or(|i| i.expanded.is_some()))
            .map(|(v, _)| v.title.clone());
        match toggles {
            Some(title) => cx.emit(PaneEvent::Toast(
                ToastKind::Info,
                format!("Double-click isn't available in {title} view. Press Enter to open."),
            )),
            None => match self.state.position_of(path) {
                Some(pos) => self.open_position(pos, cx),
                None => self.open_file(path.to_string(), cx),
            },
        }
    }

    /// Opens the selected files the listing does not have.
    pub(super) fn open_loose_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let loose: Vec<String> = self
            .state
            .selection
            .iter()
            .filter(|p| self.state.loose_file(p).is_some())
            .map(str::to_string)
            .collect();
        for path in &loose {
            self.open_file(path.clone(), cx);
        }
        !loose.is_empty()
    }

    /// The menu of a tile whose file is not one of the folder's, or that has
    /// none: what the view can do with it, and what plugins can.
    pub(super) fn open_loose_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(path) = (self.state.selection.count() == 1)
            .then(|| self.state.selection.iter().next().map(str::to_string))
            .flatten()
            .filter(|p| self.state.loose_file(p).is_some())
        else {
            return false;
        };
        let item = self
            .state
            .file_view
            .as_ref()
            .and_then(|v| v.groups.find(&path))
            .and_then(|(g, i)| Some((g.id.clone(), i.or(g.items.first())?.clone())));
        self.show_loose_menu(Some(path), item, at, window, cx);
        true
    }

    pub(super) fn on_file_view_act(
        &mut self,
        a: &FileViewAct,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let event = FileViewEvent::Act {
            group: a.group.clone(),
            item: a.item.clone(),
            action: a.action.clone(),
            target: None,
        };
        self.send_file_event(event, cx);
    }

    fn show_loose_menu(
        &mut self,
        path: Option<String>,
        item: Option<(String, FileItem)>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = |label: &str, command: MenuCommand, icon: &'static str| {
            MenuEntry::Item(MenuItem::new(label, command).icon(icon))
        };
        let mut entries: Vec<MenuEntry<MenuCommand>> = Vec::new();
        if let Some(path) = &path {
            entries.push(command(
                "Open",
                MenuCommand::action(OpenLoose(path.clone())),
                "menu-open",
            ));
            if item.as_ref().is_none_or(|(_, i)| !i.unsaved) {
                entries.push(command(
                    "Show in Folder",
                    MenuCommand::action(ShowLoose(path.clone())),
                    "menu-folder",
                ));
            }
        }
        if let Some((group, item)) = &item {
            entries.push(MenuEntry::Separator);
            entries.extend(item.actions.iter().map(|a: &FileAction| {
                let entry = MenuItem::new(
                    a.label.clone(),
                    MenuCommand::action(FileViewAct {
                        group: group.clone(),
                        item: item.id.clone(),
                        action: a.id.clone(),
                    }),
                );
                MenuEntry::Item(if a.danger { entry.danger() } else { entry })
            }));
        }
        if let Some(path) = path {
            let selection = [(path, false)];
            let host = &AppState::get(cx).plugins;
            use crate::domain::contributions::MenuGroup;
            for group in [MenuGroup::Ai, MenuGroup::Plugin] {
                entries.push(MenuEntry::Separator);
                entries.extend(host.menu_actions(group, &selection).into_iter().map(
                    |(key, label)| {
                        command(
                            &label,
                            MenuCommand::action(crate::ui::menus::RunPlugin(key)),
                            "menu-ai",
                        )
                    },
                ));
            }
        }
        let entries = crate::domain::menu::tidy(entries);
        if entries.is_empty() {
            return;
        }
        let ring = super::FocusRing::shown(self.client, cx);
        let target = self.focus.clone();
        let menu = cx.new(|cx| FileMenu::new(entries, target, ring, window, cx));
        self.show_menu(menu, at, window, cx);
    }

    // ── Drawing ───────────────────────────────────────────────────────────

    pub(super) fn render_file_view(&mut self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        self.reveal_selected_member(cx);
        let anchor = self.file_view_anchor();
        let Some((layout, sizes)) = self.file_layout() else {
            return div().size_full().into_any_element();
        };
        self.hold_file_view_anchor(anchor, &layout);
        let view = self.design_viewport().1;
        let max = (layout.height - self.clear_height()).max(0.0);
        if self.file_scroll_top() > max {
            self.set_file_scroll_top(max);
        }
        let top = self.file_scroll_top();
        let (y0, y1) = (top - OVERSCAN, top + view + OVERSCAN);
        let now = AppState::now_ms();
        let selection = &self.state.selection;
        let related = self
            .state
            .file_view
            .as_ref()
            .filter(|_| !selection.is_empty())
            .and_then(|v| v.groups.lineage(|p| selection.is_selected(p)));
        let mut lines: Vec<AnyElement> = Vec::new();
        let mut tiles: Vec<AnyElement> = Vec::new();
        for row in layout.rows_between(y0, y1) {
            let (row_top, height) = row_edges(row.top, sizes.pitch, tk);
            for (column, cell) in layout.row_cells(row, sizes.columns).iter().enumerate() {
                let tile = match cell {
                    Cell::Create => Some(self.render_tile_create(tk, cx)),
                    Cell::Entry(pos) => self.tile(*pos, now, sizes.cell_width, tk, cx),
                    Cell::Group { id, cover } => {
                        self.group_tile(id, *cover, now, sizes.cell_width, related.as_ref(), tk, cx)
                    }
                };
                let x = sizes.pad_x + column as f32 * (sizes.cell_width + sizes.gap);
                tiles.extend(tile.map(|tile| {
                    div()
                        .absolute()
                        .left(tk.px(x))
                        .top(row_top)
                        .w(tk.px(sizes.cell_width))
                        .h(height)
                        .child(tile)
                        .into_any_element()
                }));
            }
            let Some(band) = &row.band else { continue };
            lines.push(self.band_lines(row, band, related.as_ref(), (y0, y1), tk));
            for t in &band.tiles {
                let y = row.band_top + t.y;
                if y + t.height < y0 || y > y1 {
                    continue;
                }
                let tile = self
                    .state
                    .file_view
                    .as_ref()
                    .and_then(|v| v.groups.get(&row.open[t.group]))
                    .and_then(|g| Some((g.id.clone(), g.items.get(t.item)?.clone())))
                    .map(|(group, item)| {
                        let dim = related
                            .as_ref()
                            .is_some_and(|r| !r.contains(&(group.clone(), item.id.clone())));
                        self.item_tile(&group, &item, dim, &sizes.item, tk, cx)
                    });
                tiles.extend(tile.map(|tile| {
                    div()
                        .absolute()
                        .left(tk.px(t.x))
                        .top(tk.px(y))
                        .w(tk.px(t.width))
                        .h(tk.px(t.height))
                        .child(tile)
                        .into_any_element()
                }));
            }
        }
        let content = div()
            .id("file-view")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.files.scroll)
            // Before any tile says it is the one pressed.
            .capture_any_mouse_down(
                cx.listener(|this, _: &MouseDownEvent, _, _| this.files.pressed_item = None),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(tk.px(layout.height + self.clipboard_room))
                    .child(self.scroller_probe())
                    // Connectors first, so every tile paints over them.
                    .children(lines)
                    .children(tiles),
            );
        crate::ui::scrollbar::with_vertical(content, "tiles-vbar", &self.files.scroll, tk)
    }

    /// What stays where it is on screen when the layout changes: the first
    /// file in view.
    fn file_view_anchor(&self) -> Option<(String, f32)> {
        let layout = self.drawn_file_layout()?;
        let top = self.file_scroll_top();
        if top <= 0.0 {
            return None;
        }
        layout.spots().first_below(top)
    }

    fn hold_file_view_anchor(&self, anchor: Option<(String, f32)>, layout: &Layout) {
        let Some((path, was)) = anchor else { return };
        if let Some(rect) = layout.spots().rect(&path) {
            if (rect.y - was).abs() > 0.5 {
                self.set_file_scroll_top(self.file_scroll_top() + rect.y - was);
            }
        }
    }

    /// A group's tile in the grid: its cover as the listing would show it,
    /// over the edges of what is behind, with its count and disclosure.
    #[allow(clippy::too_many_arguments)]
    fn group_tile(
        &self,
        id: &str,
        cover: Option<usize>,
        now: i64,
        width: f32,
        related: Option<&HashSet<(String, String)>>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let group = self.state.file_view.as_ref()?.groups.get(id)?.clone();
        let tile = match cover {
            Some(pos) => self.tile(pos, now, width, tk, cx)?,
            None => self.loose_cover(&group, width, tk, cx),
        };
        let layout = self.state.tile_layout;
        let icon = layout.icon();
        let accent = tk.c(|t| t.accent);
        // The icon square's box within the cell.
        let square = |el: Div| {
            el.absolute()
                .left(relative(0.5))
                .ml(tk.px(-icon / 2.0))
                .top(tk.px(layout.pad_top + ITEM_BORDER))
                .size(tk.px(icon))
        };
        let sheet = |n: f32| {
            square(div())
                .mt(tk.px(-3.0 * n))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(tk.px(4.0 * n))
                        .right(tk.px(4.0 * n))
                        .h(tk.px(8.0))
                        .rounded_t(tk.radius(4.))
                        .border_1()
                        .border_color(tk.c(|t| t.text_tertiary))
                        .bg(tk.c(|t| t.background)),
                )
                .into_any_element()
        };
        let sheets = (1..group.count.min(3)).rev().map(|n| sheet(n as f32));
        let toggle = {
            let event = FileViewEvent::OpenGroup {
                group: group.id.clone(),
                open: !group.open,
            };
            let el = div()
                .id(SharedString::from(format!("group-caret-{id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(if group.open { "Collapse" } else { "Expand" })
                .absolute()
                .left(relative(0.5))
                .ml(tk.px(icon / 2.0 - 14.0))
                .top(tk.px(layout.pad_top + icon - 14.0))
                .h(tk.px(20.))
                .min_w(tk.px(20.))
                .px(tk.px(4.))
                .flex()
                .items_center()
                .justify_center()
                .gap(tk.px(1.))
                .rounded_full()
                .border_1()
                .border_color(if group.open {
                    accent
                } else {
                    tk.c(|t| t.control_stroke)
                })
                .bg(tk.c(|t| t.background))
                .text_size(tk.text_px(10.))
                .text_color(if group.open {
                    accent
                } else {
                    tk.c(|t| t.text_secondary)
                })
                .cursor_pointer()
                .hover(move |s| s.border_color(accent))
                .child(SharedString::from(group.count.to_string()))
                .child(
                    Icon::new(if group.open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .with_size(tk.px(10.)),
                );
            Self::own_press(el, cx, move |this, cx| {
                this.press_claimed = super::Press::Claimed;
                this.send_file_event(event.clone(), cx)
            })
        };
        let spinner = group.busy.then(|| {
            square(div()).child(div().absolute().top(tk.px(3.)).right(tk.px(3.)).child(
                crate::ui::spinner::spinner(
                    SharedString::from(format!("group-busy-{id}")),
                    crate::ui::spinner::Size::ProgressRow,
                    tk,
                ),
            ))
        });
        let unsaved = group.unsaved.then(|| {
            square(div()).child(
                div()
                    .id(SharedString::from(format!("group-unsaved-{id}")))
                    .test_support()
                    .absolute()
                    .left(tk.px(-3.))
                    .top(tk.px(-3.))
                    .size(tk.px(10.))
                    .rounded_full()
                    .border(tk.px(2.))
                    .border_color(tk.c(|t| t.background))
                    .bg(tk.c(|t| t.caution)),
            )
        });
        let dim = group.open
            && related.is_some_and(|r| !r.contains(&(group.id.clone(), group.id.clone())));
        Some(
            div()
                .id(SharedString::from(format!("group-{id}")))
                .test_support()
                .relative()
                .size_full()
                .when(dim, |d| d.opacity(0.78))
                .children(sheets)
                .child(tile)
                .children(spinner)
                .children(unsaved)
                .child(toggle)
                .into_any_element(),
        )
    }

    /// The cover of a group none of whose files is the folder's own.
    fn loose_cover(
        &self,
        group: &FileGroup,
        width: f32,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = self.state.tile_layout;
        let path = group.path.clone().filter(|_| group.available);
        let selected = path
            .as_deref()
            .is_some_and(|p| self.state.selection.is_selected(p));
        let picture = path
            .as_deref()
            .and_then(|p| {
                self.loose_thumbnail(
                    p,
                    group.version,
                    layout.tile,
                    (layout.icon(), layout.icon()),
                    tk,
                    cx,
                )
            })
            .unwrap_or_else(|| self.blank_picture(group.busy, layout.icon(), tk));
        let label = layout.show_names.then(|| {
            let inner = width * tk.scale - 2.0 * layout.inset_x_device(tk.scale);
            let lines = super::tiles::label_lines(&group.title, 0, inner, tk, group.open, cx);
            div()
                .h(tk.px(thumbnails::TILE_NAME_BLOCK))
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .text_size(tk.text_px(13.))
                .line_height(relative(1.4))
                .text_color(tk.c(|t| t.text_primary))
                .children(lines.into_iter().map(|l| {
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .child(l.clone().test_text(l))
                }))
        });
        let shell = self.loose_shell(
            format!("group-cover-{}", group.id),
            path,
            (group.id.clone(), group.items.first().cloned()),
            cx,
        );
        self.tile_frame(shell, tk)
            .rounded(tk.radius(12.))
            .border_1()
            .border_color(transparent_black())
            .map(|d| self.selected_look(d, selected, tk))
            .child(
                div()
                    .flex_none()
                    .size(tk.px(layout.icon()))
                    .rounded(tk.radius(crate::ui::settings::RADIUS_SM))
                    .overflow_hidden()
                    .bg(tk.c(|t| t.hover.over(t.card)))
                    .child(picture),
            )
            .children(label)
            .into_any_element()
    }

    fn selected_look<E: Styled + StatefulInteractiveElement>(
        &self,
        el: E,
        selected: bool,
        tk: &Tokens,
    ) -> E {
        if selected {
            el.bg(tk.c(|t| t.selection()))
        } else {
            let hover = tk.c(|t| t.hover);
            el.hover(move |s| s.bg(hover))
        }
    }

    /// The box of a tile that is no entry of the listing. With a file it is
    /// selected as an entry is; it cannot be dragged, dropped on or renamed,
    /// since it is not the folder's.
    fn loose_shell(
        &self,
        id: String,
        path: Option<String>,
        (group, item): (String, Option<FileItem>),
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let mut el = div()
            .id(SharedString::from(id))
            .test_support()
            .relative()
            .cursor_pointer();
        let Some(path) = path else {
            // Nothing to select: a press opens or closes a cover, and the
            // menu has what the view can do.
            let is_cover = item.as_ref().is_none_or(|i| i.id == group);
            let open = item.is_some();
            let menu = item.map(|i| (group.clone(), i));
            return el
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                        this.press_claimed = super::Press::Claimed;
                        this.focus.focus(w, cx);
                        cx.emit(PaneEvent::Activated);
                        if is_cover {
                            let event = FileViewEvent::OpenGroup {
                                group: group.clone(),
                                open: !open,
                            };
                            this.send_file_event(event, cx);
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        w.prevent_default();
                        this.show_loose_menu(None, menu.clone(), e.position, w, cx);
                    }),
                );
        };
        let (left, right, clicked) = (path.clone(), path.clone(), path.clone());
        el = el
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
        let cursor =
            (self.state.selection.cursor() == Some(path.as_str())).then(|| self.cursor_row.clone());
        let hits = self.marquee.hits.clone();
        el.on_prepaint(move |bounds, window, _| {
            Self::record_hit(&hits, path, bounds, window);
            if let Some(slot) = cursor {
                slot.set(Some(bounds));
            }
        })
    }

    fn loose_thumbnail(
        &self,
        path: &str,
        version: Option<FileVersion>,
        size: TileSize,
        (width, height): (f32, f32),
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let name = crate::domain::paths::basename(path);
        if !thumbnails::wants_thumbnail(name, false) {
            return None;
        }
        let version = version.unwrap_or_default();
        let key = ThumbKey {
            path: path.to_string(),
            version: (
                Some(version.modified.div_euclid(1000)),
                version.modified.rem_euclid(1000) as u32 * 1_000_000,
                version.size,
            ),
            size,
            form: ThumbForm::Full,
        };
        self.covering_thumbnail(key, name, (width, height), px(0.), tk, cx)
    }

    /// In place of a picture there is none of: a spinner while it is made.
    fn blank_picture(&self, busy: bool, glyph: f32, tk: &Tokens) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(if busy {
                crate::ui::spinner::spinner(
                    "file-view-busy",
                    crate::ui::spinner::Size::ProgressRow,
                    tk,
                )
                .into_any_element()
            } else {
                Icon::new(IconName::GalleryVerticalEnd)
                    .with_size(tk.px((glyph / 3.0).clamp(16.0, 40.0)))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .into_any_element()
            })
            .into_any_element()
    }

    /// One tile of an open group.
    #[allow(clippy::too_many_arguments)]
    fn item_tile(
        &self,
        group: &str,
        item: &FileItem,
        dim: bool,
        sizes: &ItemSizes,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = item.path.clone().filter(|_| item.available);
        let entry = path.as_deref().and_then(|p| self.state.position_of(p));
        let texts: Option<RowTexts> = entry.and_then(|pos| self.entry_texts(pos, 0, cx));
        let selected = path
            .as_deref()
            .is_some_and(|p| self.state.selection.is_selected(p));
        let editing = path.as_deref().is_some_and(|p| {
            matches!(&self.state.edit, Some(super::InlineEdit::Rename { path, .. }) if path == p)
        });
        let accent = tk.c(|t| t.accent);
        let caution = tk.c(|t| t.caution);
        let inner = sizes.width - 2.0 * (ITEM_BORDER + ITEM_PAD);
        let tile_size = self.state.tile_layout.tile;
        let picture = path
            .as_deref()
            .filter(|_| !item.busy)
            .and_then(|p| match (entry, &texts) {
                (Some(pos), Some(texts)) => self.thumb_key(pos, texts, tile_size).and_then(|k| {
                    self.covering_thumbnail(k, &texts.name, (inner, sizes.image), px(0.), tk, cx)
                }),
                _ => self.loose_thumbnail(p, item.version, tile_size, (inner, sizes.image), tk, cx),
            })
            .unwrap_or_else(|| self.blank_picture(item.busy, sizes.image, tk));
        let small = |text: String, color: Hsla| {
            div()
                .h(tk.px(13.))
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(tk.text_px(10.))
                .line_height(tk.px(13.))
                .text_color(color)
                .child(SharedString::from(text.clone()).test_text(text))
        };
        let muted = tk.c(|t| t.text_secondary);
        let place = item.place.as_ref().map(|place| {
            let (kind, color) = match place.kind {
                PlaceKind::Outside => ("Outside", caution),
                PlaceKind::Subfolder => ("Subfolder", accent),
            };
            let kind = match &item.status {
                Some(status) => format!("{kind} \u{00B7} {status}"),
                None => kind.to_string(),
            };
            div()
                .h(tk.px(crate::domain::file_view::ITEM_PLACE))
                .w_full()
                .child(small(kind, color))
                .child(small(place.location.clone(), muted))
        });
        let status = item
            .status
            .as_ref()
            .filter(|_| item.place.is_none())
            .map(|s| small(s.clone(), muted));
        let caret = item.expanded.map(|open| {
            let event = FileViewEvent::Toggle {
                group: group.to_string(),
                item: item.id.clone(),
            };
            let el = div()
                .id(SharedString::from(format!("item-caret-{}", item.id)))
                .test_support()
                .role(Role::Button)
                .aria_label(if open { "Collapse" } else { "Expand" })
                .flex_none()
                .size(tk.px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(tk.radius(4.))
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.text_color(accent))
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .with_size(tk.px(11.)),
                );
            Self::own_press(el, cx, move |this, cx| {
                this.press_claimed = super::Press::Claimed;
                this.send_file_event(event.clone(), cx)
            })
        });
        let label = div()
            .h(tk.px(ITEM_LABEL))
            .w_full()
            .flex()
            .items_center()
            .gap(tk.px(3.))
            .child(if editing {
                div().flex_1().min_w_0().child(self.editor_anchor(tk))
            } else {
                let title = SharedString::from(item.title.clone());
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(tk.text_px(11.))
                    .line_height(tk.px(14.))
                    .child(title.clone().test_text(title))
            })
            .when(item.unsaved, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("item-unsaved-{}", item.id)))
                        .test_support()
                        .flex_none()
                        .size(tk.px(6.))
                        .rounded_full()
                        .bg(caution),
                )
            })
            .children(caret);
        let id = format!("item-{}", item.id);
        let shell = match (entry, &texts) {
            (Some(pos), Some(texts)) => self.row_shell(pos, texts, selected, tk, cx),
            _ => self.loose_shell(
                id.clone(),
                path.clone(),
                (group.to_string(), Some(item.clone())),
                cx,
            ),
        };
        let surface = tk.c(|t| t.card.over(t.background));
        let card = shell
            .flex()
            .flex_col()
            .w_full()
            .h(tk.px(sizes.card(item)))
            .p(tk.px(ITEM_PAD))
            .rounded(tk.radius(8.))
            .border_1()
            .bg(if selected {
                tk.c(|t| t.selection().over(t.card.over(t.background)))
            } else {
                surface
            })
            .border_color(if selected {
                accent
            } else {
                tk.c(|t| t.surface_stroke)
            })
            .when(item.discarded, |d| d.border_dashed())
            .when_some(item_tooltip(item), |d, text| d.gtk_tooltip(text))
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .h(tk.px(sizes.image))
                    .rounded(tk.radius(3.))
                    .overflow_hidden()
                    .bg(tk.c(|t| t.hover))
                    .child(picture),
            )
            .child(label)
            .children(place)
            .children(status);
        let hint = item.hint.clone().map(|hint| {
            div()
                .h(tk.px(ITEM_HINT))
                .w_full()
                .text_center()
                .text_size(tk.text_px(10.))
                .line_height(tk.px(16.))
                .whitespace_nowrap()
                .text_color(muted)
                .child(SharedString::from(hint.clone()).test_text(hint))
        });
        let tile = div()
            .id(SharedString::from(format!("tile-{id}")))
            .test_support()
            .relative()
            .size_full()
            .capture_any_mouse_down({
                let tile = (group.to_string(), item.id.clone());
                cx.listener(move |this, _: &MouseDownEvent, _, _| {
                    this.files.pressed_item = Some(tile.clone())
                })
            })
            .group("file-item")
            .when(dim, |d| d.opacity(0.78))
            .child(card)
            .children(hint)
            .children(self.references(item, tk, cx))
            .children(self.item_actions(group, item, tk, cx));
        match &self.files.arrived {
            Some((added, at)) if added.contains(&item.id) => {
                let since = cx
                    .background_executor()
                    .now()
                    .saturating_duration_since(*at);
                crate::ui::motion::fade_in_after(
                    tile,
                    ElementId::from(SharedString::from(format!("fade-{id}"))),
                    Duration::from_millis(150),
                    since,
                    crate::domain::easing::ease,
                )
            }
            _ => tile.into_any_element(),
        }
    }

    /// The first two of a tile's actions, over its picture while the pointer
    /// is on it; all of them are in its menu.
    fn item_actions(
        &self,
        group: &str,
        item: &FileItem,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if item.actions.is_empty() {
            return None;
        }
        let shown = item
            .actions
            .iter()
            .filter(|a| !a.label.ends_with('\u{2026}'));
        let buttons: Vec<AnyElement> = shown
            .take(2)
            .map(|action| {
                let event = FileViewEvent::Act {
                    group: group.to_string(),
                    item: item.id.clone(),
                    action: action.id.clone(),
                    target: None,
                };
                let hover = tk.c(|t| t.hover.over(t.background));
                let el = div()
                    .id(SharedString::from(format!("act-{}-{}", action.id, item.id)))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(action.label.clone())
                    .px(tk.px(6.))
                    .h(tk.px(20.))
                    .flex()
                    .items_center()
                    .rounded(tk.radius(4.))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke))
                    .text_size(tk.text_px(10.))
                    .text_color(if action.danger {
                        tk.c(|t| t.status_text.critical)
                    } else {
                        tk.c(|t| t.text_primary)
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(SharedString::from(action.label.clone()));
                Self::own_press(el, cx, move |this, cx| {
                    this.press_claimed = super::Press::Claimed;
                    this.send_file_event(event.clone(), cx)
                })
                .into_any_element()
            })
            .collect();
        Some(
            div()
                .absolute()
                .top(tk.px(8.))
                .left(tk.px(8.))
                .flex()
                .gap(tk.px(3.))
                .invisible()
                .group_hover("file-item", |s| s.visible())
                .children(buttons)
                .into_any_element(),
        )
    }

    /// The files elsewhere a tile was also made from, at its top right.
    fn references(
        &self,
        item: &FileItem,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if item.references.is_empty() {
            return None;
        }
        let all = self.files.unfolded.contains(&item.id) || item.references.len() <= REFERENCES;
        let shown = |i: usize, r: &FileReference| {
            all || i < REFERENCES || self.state.selection.is_selected(&r.path)
        };
        let mut drawn: Vec<AnyElement> = Vec::new();
        for (i, r) in item.references.iter().enumerate() {
            if shown(i, r) {
                drawn.push(self.reference(item, r, tk, cx));
            }
        }
        let hidden = item.references.len() - drawn.len();
        if hidden > 0 {
            let id = item.id.clone();
            let el = div()
                .id(SharedString::from(format!("refs-more-{id}")))
                .test_support()
                .size(tk.px(REFERENCE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(tk.c(|t| t.control_stroke))
                .bg(tk.c(|t| t.background))
                .text_size(tk.text_px(10.))
                .cursor_pointer()
                .child(SharedString::from(format!("+{hidden}")));
            drawn.push(
                Self::own_press(el, cx, move |this, cx| {
                    this.press_claimed = super::Press::Claimed;
                    this.files.unfolded.insert(id.clone());
                    cx.notify();
                })
                .into_any_element(),
            );
        }
        Some(
            div()
                .absolute()
                .top(tk.px(-6.))
                .right(tk.px(-6.))
                .left(tk.px(6.))
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(tk.px(2.))
                .children(drawn)
                .into_any_element(),
        )
    }

    fn reference(
        &self,
        item: &FileItem,
        r: &FileReference,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = r.available && self.state.selection.is_selected(&r.path);
        let size = thumbnails::tile_layout(thumbnails::ThumbnailSize::Small).tile;
        let picture = r
            .available
            .then(|| self.loose_thumbnail(&r.path, r.version, size, (REFERENCE, REFERENCE), tk, cx))
            .flatten();
        let color = if selected {
            tk.c(|t| t.accent)
        } else if r.place == PlaceKind::Outside {
            tk.c(|t| t.caution)
        } else {
            tk.c(|t| t.control_stroke)
        };
        let path = r.path.clone();
        let event = self.state.file_view.as_ref().and_then(|v| {
            Some(FileViewEvent::Toggle {
                group: v.groups.group_of(&item.id)?.to_string(),
                item: r.id.clone(),
            })
        });
        let available = r.available;
        let el = div()
            .id(SharedString::from(format!("ref-{}-{}", item.id, r.id)))
            .test_support()
            .size(tk.px(REFERENCE))
            .rounded_full()
            .overflow_hidden()
            .border(tk.px(if selected { 2. } else { 1. }))
            .border_color(color)
            .bg(tk.c(|t| t.background))
            .cursor_pointer()
            .gtk_tooltip(SharedString::from(r.title.clone()))
            .map(|d| match picture {
                Some(picture) => d.child(picture),
                None => d
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(IconName::File).with_size(tk.px(12.))),
            });
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                this.press_claimed = super::Press::Claimed;
                this.focus.focus(w, cx);
                cx.emit(PaneEvent::Activated);
                let was = this.state.selection.is_selected(&path);
                let toggle = e.modifiers.control || e.modifiers.platform;
                if available {
                    if toggle {
                        this.state.selection.toggle(path.clone());
                    } else {
                        this.state.selection.select_only(path.clone());
                    }
                }
                // As on a tile: the first click shows what was made from it,
                // the next flips that.
                if let Some(event) = event.clone().filter(|_| !toggle) {
                    let event = match event {
                        FileViewEvent::Toggle { group, item } if !was => {
                            FileViewEvent::Expand { group, item }
                        }
                        event => event,
                    };
                    this.send_file_event(event, cx);
                }
                cx.notify();
            }),
        )
        .into_any_element()
    }

    /// The connectors of one row's open groups.
    fn band_lines(
        &self,
        row: &Row,
        band: &Band,
        related: Option<&HashSet<(String, String)>>,
        (y0, y1): (f32, f32),
        tk: &Tokens,
    ) -> AnyElement {
        let groups = self.state.file_view.as_ref().map(|v| &v.groups);
        let item = |group: usize, item: usize| {
            groups
                .and_then(|g| g.get(&row.open[group]))
                .and_then(|g| g.items.get(item))
        };
        let lit = |group: usize, at: usize| {
            related.is_some_and(|r| {
                item(group, at)
                    .is_some_and(|i| r.contains(&(row.open[group].clone(), i.id.clone())))
            })
        };
        let place = |group: usize, at: usize| item(group, at).and_then(|i| i.place.as_ref());
        let (from, to) = (y0 - row.band_top, y1 - row.band_top);
        let mut drawing = Drawing::default();
        for net in &band.nets {
            let (top, bottom) = net.span();
            if bottom < from || top > to {
                continue;
            }
            let tone =
                net.from
                    .iter()
                    .find_map(|&i| place(net.group, i))
                    .map_or(Tone::Plain, |p| match p.kind {
                        PlaceKind::Outside => Tone::Outside,
                        PlaceKind::Subfolder => Tone::Subfolder,
                    });
            let source_lit = net.from.iter().any(|&i| lit(net.group, i));
            let end_lit = |to: EndAt| {
                source_lit
                    && match to {
                        EndAt::Item(i) => lit(net.group, i),
                        EndAt::Junction(j) => band.nets.get(j).is_some_and(|j| {
                            j.ends
                                .iter()
                                .any(|e| matches!(e.to, EndAt::Item(i) if lit(net.group, i)))
                        }),
                    }
            };
            drawing.net(net, (from, to), tone, end_lit);
        }
        for step in &band.steps {
            if step.y < from || step.y > to {
                continue;
            }
            let on = lit(step.group, step.from) && lit(step.group, step.to);
            drawing.step((step.x0, step.x1, step.y), on);
        }
        drawing.element(row.band_top, band, tk)
    }
}

/// Where a list `view` high, scrolled to `top`, scrolls to show what lies
/// between `y0` and `y1`: no further than it must.
pub(super) fn reveal_top(top: f32, view: f32, y0: f32, y1: f32) -> f32 {
    if y0 < top + GRID_TOP {
        y0 - GRID_TOP
    } else if y1 > top + view - GRID_TOP {
        y1 + GRID_TOP - view
    } else {
        top
    }
}

/// What a tile says when the pointer rests on it.
fn item_tooltip(item: &FileItem) -> Option<SharedString> {
    let lines: Vec<&str> = item
        .description
        .iter()
        .chain(&item.details)
        .map(String::as_str)
        .collect();
    (!lines.is_empty()).then(|| SharedString::from(lines.join("\n")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tone {
    Plain,
    Subfolder,
    Outside,
    Lit,
}

/// The connectors in view, by tone, in the band's coordinates.
#[derive(Default)]
struct Drawing {
    lines: Vec<(Tone, Vec<(f32, f32)>)>,
    /// Arrowheads: the tip, and whether it points right rather than down.
    arrows: Vec<(Tone, (f32, f32), bool)>,
    dots: Vec<(Tone, (f32, f32))>,
}

impl Drawing {
    /// Adds the parts of `net` that show between `from` and `to`. A net's
    /// ends are in order from top to bottom, so the last one drawn covers
    /// the shared part of all others.
    fn net(&mut self, net: &Net, (from, to): (f32, f32), tone: Tone, lit: impl Fn(EndAt) -> bool) {
        let on: Vec<bool> = net.ends.iter().map(|e| lit(e.to)).collect();
        let last = net.ends.len().saturating_sub(1);
        let last_on = on.iter().rposition(|&l| l);
        let first = net.ends.partition_point(|e| e.y < from);
        let end = net.ends.partition_point(|e| e.track <= to);
        for (i, e) in net.ends.iter().enumerate() {
            let shown = (first..end).contains(&i);
            if !shown && i != last && Some(i) != last_on {
                continue;
            }
            let tone = if on[i] { Tone::Lit } else { tone };
            let mut path = net.path(e);
            if matches!(e.to, EndAt::Item(_)) {
                self.arrows.push((tone, (e.x, e.y), false));
                if let Some(tip) = path.last_mut() {
                    tip.1 -= ARROW_LENGTH - 1.0;
                }
            }
            self.lines.push((tone, path));
        }
        if net.is_junction() {
            let tone = if last_on.is_some() { Tone::Lit } else { tone };
            self.dots.push((tone, net.start));
        }
    }

    fn step(&mut self, (x0, x1, y): (f32, f32, f32), lit: bool) {
        let tone = if lit { Tone::Lit } else { Tone::Plain };
        self.lines
            .push((tone, vec![(x0, y), (x1 - ARROW_LENGTH + 1.0, y)]));
        self.arrows.push((tone, (x1, y), true));
    }

    fn element(mut self, band_top: f32, band: &Band, tk: &Tokens) -> AnyElement {
        // Lit ones last, over the others.
        self.lines.sort_by_key(|(tone, _)| *tone);
        self.arrows.sort_by_key(|(tone, ..)| *tone);
        self.dots.sort_by_key(|(tone, _)| *tone);
        let scale = tk.scale;
        let color = {
            let lit = tk.c(|t| t.accent);
            let plain = tk.c(|t| t.text_tertiary);
            let subfolder = tk.c(|t| t.accent.mix_transparent(55.0));
            let outside = tk.c(|t| t.caution);
            move |tone: Tone| match tone {
                Tone::Lit => lit,
                Tone::Plain => plain,
                Tone::Subfolder => subfolder,
                Tone::Outside => outside,
            }
        };
        let hang = -band.nets.iter().map(|n| n.start.1).fold(0.0f32, f32::min);
        div()
            .id("file-view-lines")
            .test_support()
            .absolute()
            .left_0()
            .top(tk.px(band_top - hang))
            .w(tk.px(band.width))
            .h(tk.px(band.height + hang))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let at = |(x, y): (f32, f32)| {
                            bounds.origin + point(px(x * scale), px((y + hang) * scale))
                        };
                        // One path per tone: they are drawn in few calls,
                        // and lines of one net that overlap do not darken.
                        for tone in [Tone::Plain, Tone::Subfolder, Tone::Outside, Tone::Lit] {
                            let width = if tone == Tone::Lit { LINE_LIT } else { LINE };
                            let mut stroke = PathBuilder::stroke(px(width * scale));
                            let mut any = false;
                            for (_, line) in self.lines.iter().filter(|(t, _)| *t == tone) {
                                any = true;
                                rounded(line, &mut stroke, &at);
                            }
                            if let Some(path) = any.then(|| stroke.build().ok()).flatten() {
                                window.paint_path(path, color(tone));
                            }
                            let mut fill = PathBuilder::fill();
                            let mut any = false;
                            for &(_, (x, y), right) in
                                self.arrows.iter().filter(|(t, ..)| *t == tone)
                            {
                                any = true;
                                let half = ARROW_WIDTH / 2.0;
                                let (a, b) = if right {
                                    let x = x - ARROW_LENGTH;
                                    ((x, y - half), (x, y + half))
                                } else {
                                    let y = y - ARROW_LENGTH;
                                    ((x - half, y), (x + half, y))
                                };
                                fill.move_to(at((x, y)));
                                fill.line_to(at(a));
                                fill.line_to(at(b));
                                fill.close();
                            }
                            if let Some(path) = any.then(|| fill.build().ok()).flatten() {
                                window.paint_path(path, color(tone));
                            }
                        }
                        for &(tone, (x, y)) in &self.dots {
                            let r = 2.5;
                            let dot = Bounds::from_corners(at((x - r, y - r)), at((x + r, y + r)));
                            window.paint_quad(fill(dot, color(tone)).corner_radii(px(r * scale)));
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

/// Adds the polyline `points` with rounded corners.
fn rounded(
    points: &[(f32, f32)],
    path: &mut PathBuilder,
    at: &impl Fn((f32, f32)) -> Point<Pixels>,
) {
    let Some((&first, rest)) = points.split_first() else {
        return;
    };
    path.move_to(at(first));
    let mut from = first;
    for (i, &corner) in rest.iter().enumerate() {
        let Some(&next) = rest.get(i + 1) else {
            path.line_to(at(corner));
            break;
        };
        let length = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() + (a.1 - b.1).abs();
        let r = CORNER
            .min(length(from, corner) / 2.0)
            .min(length(corner, next) / 2.0);
        let toward = |a: (f32, f32), b: (f32, f32)| {
            let d = length(a, b).max(f32::EPSILON);
            (a.0 + (b.0 - a.0) / d * r, a.1 + (b.1 - a.1) / d * r)
        };
        let (enter, leave) = (toward(corner, from), toward(corner, next));
        path.line_to(at(enter));
        path.curve_to(at(leave), at(corner));
        from = corner;
    }
}
