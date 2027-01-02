//! The home screen a new tab opens on (#2488): a search over the folders the
//! user goes to, the sidebar's entries as a folder's tiles, and the recent
//! folders beside the recently closed tabs. A new pane opens on one too. The pane
//! behind it has loaded no folder: opening one ends the screen
//! (`PaneView::leave_home`), and so does `ensure_loaded`, which opens the
//! folder it came from.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use super::*;
use crate::domain::file_icons::pixel::whole_size;
use crate::domain::file_icons::IconPack;
use crate::domain::layout::{AddressBar, SidebarStyle};
use crate::domain::place_icons;
use crate::domain::quick_open::{match_folders, Hit, RecentEntry};
use crate::domain::thumbnails::{tile_layout, ThumbnailSize, TILE_ICON_GAP, TILE_NAME_LINE};
use crate::ui::icons::{artwork_image, entry_icon, glyph, picture};
use crate::ui::sidebar::{press_row, Row};

/// What a tab on its home screen is called.
pub(super) const TITLE: &str = "New tab";
/// What a pane of a split on its home screen is called.
pub(super) const PANE_TITLE: &str = "New pane";
/// Folders a search lists.
const RESULTS: usize = 10;
/// The screen's width, in design px, as is every measure here.
const WIDTH: f32 = 528.;
/// The search field's height.
const FIELD: f32 = 34.;
/// The room between the field, the tiles and the lists.
const GAP: f32 = 14.;
/// The room under the lists.
const BOTTOM: f32 = 16.;
/// A tile's padding above and below, and at its sides.
const TILE_PAD: (f32, f32) = (6., 4.);
/// A list's heading, and one of its lines with its icon.
const HEADING: f32 = 24.;
const ROW: f32 = 32.;
/// Past 24, for the icon packs' large art: a badge on the small is a blur.
const ROW_ICON: f32 = 25.;
/// The least column with room for two things side by side: the two lists,
/// or a folder's name and where it is.
const BESIDE: f32 = 320.;
/// The room at each side of the column.
const MARGIN: f32 = 16.;

/// The room above the search in a pane `height` tall.
fn top(height: f32) -> f32 {
    (height * 0.06).clamp(BOTTOM, 72.)
}

/// How wide the places' grid is: `count` tiles in as few rows as fit in
/// `width`, evenly filled, so that eight with room for six are four and four.
fn tile_columns(count: usize, width: f32) -> usize {
    let least = tile_layout(ThumbnailSize::Small).min_width;
    let fit = ((width / least) as usize).max(1);
    let rows = count.div_ceil(fit).max(1);
    count.div_ceil(rows).max(1)
}

fn tile_height() -> f32 {
    let icon = tile_layout(ThumbnailSize::Small).icon();
    icon + TILE_ICON_GAP + TILE_NAME_LINE + 2. * TILE_PAD.0
}

/// The home screen's own state: the query and the result Enter opens. The
/// pane stands at the user's home folder, so that nothing that goes by its
/// path acts on a folder that is out of sight; the one it was opened from is
/// `PaneState::at_home`'s.
pub struct Home {
    input: Entity<InputState>,
    highlighted: usize,
    scroll: ScrollHandle,
    /// The pane's size as last drawn, in design px.
    room: Rc<Cell<(f32, f32)>>,
    _typed: Subscription,
}

/// What a tab on the folder at `path` calls it.
fn folder_title(path: &str, cx: &App) -> String {
    let name = crate::ui::drives::name_of_root(path, cx);
    wire::display(&name.unwrap_or_else(|| paths::tab_title(path)))
}

impl Home {
    fn new(pane: PaneId, window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Go to a folder"));
        let typed = cx.subscribe_in(
            &input,
            window,
            move |ws, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => ws.highlight(pane, 0, cx),
                InputEvent::PressEnter { .. } => ws.enter_from_home(pane, cx),
                _ => {}
            },
        );
        Self {
            input,
            highlighted: 0,
            scroll: ScrollHandle::new(),
            room: Rc::new(Cell::new((f32::MAX, f32::MAX))),
            _typed: typed,
        }
    }

    pub(in crate::ui) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub(in crate::ui) fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.input
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_string()
    }
}

/// The folders that match `query`: every one visited, bookmarked or in the
/// sidebar.
fn found(query: &str, cx: &App) -> Vec<Hit> {
    let state = AppState::get(cx);
    let store = &state.store;
    let now = AppState::now_ms();
    let recents = store.recent.iter().map(|e| RecentEntry {
        path: e.path.clone(),
        is_dir: e.is_dir,
    });
    let visited = store.frecency.iter().map(|e| e.path.clone());
    let system = store.system_folders(&state.home).into_iter();
    let places: Vec<String> = visited
        .chain(store.all_bookmarks().cloned())
        .chain(system.map(|(_, path)| path))
        .collect();
    let recents: Vec<RecentEntry> = recents.collect();
    match_folders(
        query,
        &recents,
        &places,
        |p| store.frecency_of(p, now),
        RESULTS,
    )
}

impl WorkspaceView {
    /// Whether pane `id` has yet to open a folder.
    pub(super) fn pane_at_home(&self, id: PaneId, cx: &App) -> bool {
        self.panes
            .get(&id)
            .is_some_and(|p| p.read(cx).home.is_some())
    }

    /// Whether the active pane shows the home screen.
    pub fn at_home(&self, cx: &App) -> bool {
        self.pane_at_home(self.model.active_pane(), cx)
    }

    /// Whether the active tab is a home screen and nothing else.
    pub(super) fn home_alone(&self, cx: &App) -> bool {
        self.at_home(cx) && self.model.active_tab().panes().len() == 1
    }

    pub(super) fn open_home_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_address_edit(window, cx);
        let id = self.insert_home(window, cx);
        self.model.new_tab(id);
        self.focus_active(window, cx);
        self.persist_session(cx);
    }

    /// A pane on the home screen, for a new tab or a split, opened from the
    /// active one's folder and with its view.
    pub(super) fn insert_home(&mut self, window: &mut Window, cx: &mut Context<Self>) -> PaneId {
        let pane = self.active_pane();
        let source = &pane.read(cx).state;
        let from = source.at_home().unwrap_or(source.path()).to_string();
        let home = &AppState::get(cx).home;
        let mut state = PaneState::split_at(source, home);
        state.start_at_home(home, from);
        let id = self.alloc_pane();
        self.insert_home_pane(id, state, window, cx);
        id
    }

    /// Pane `id` on the home screen, which its `state` is at.
    pub(super) fn insert_home_pane(
        &mut self,
        id: PaneId,
        state: PaneState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.insert_pane(id, state, false, window, cx);
        let home = Home::new(id, window, cx);
        pane.update(cx, |p, _| p.home = Some(home));
    }

    /// Pane `id` shows the home screen it started on again, as a new one
    /// (#2516).
    pub(super) fn back_home(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(&id) else {
            return;
        };
        let state = pane.read(cx).state.back_at_home();
        self.end_address_edit(window, cx);
        self.insert_home_pane(id, state, window, cx);
        if self.model.active_pane() == id {
            self.focus_active(window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    fn highlight(&mut self, pane: PaneId, index: usize, cx: &mut Context<Self>) {
        if let Some(pane) = self.panes.get(&pane) {
            pane.update(cx, |p, _| {
                if let Some(home) = &mut p.home {
                    home.highlighted = index;
                }
            });
        }
        cx.notify();
    }

    /// Enter in the search: its highlighted folder, or with nothing typed the
    /// folder it came from.
    fn enter_from_home(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(&id).cloned() else {
            return;
        };
        let Some(home) = &pane.read(cx).home else {
            return;
        };
        let (query, at) = (home.query(cx), home.highlighted);
        if query.is_empty() {
            let from = pane.read(cx).state.at_home().map(str::to_string);
            if let Some(from) = from {
                pane.update(cx, |p, cx| p.navigate_exact(&from, cx));
            }
        } else {
            let Some(hit) = found(&query, cx).into_iter().nth(at) else {
                return;
            };
            pane.update(cx, |p, cx| p.navigate(&hit.path, cx));
        }
    }

    /// The arrows move the highlight and Escape clears the query. A key in
    /// another pane's screen, which Tab reaches, makes that pane active.
    fn home_key(
        &mut self,
        id: PaneId,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_pane_event(id, &PaneEvent::Activated, window, cx);
        let pane = self.active_pane();
        let Some(home) = &pane.read(cx).home else {
            return;
        };
        let (query, at, input) = (home.query(cx), home.highlighted, home.input.clone());
        if query.is_empty() || !home.holds_focus(window, cx) {
            return;
        }
        let count = found(&query, cx).len();
        match e.keystroke.key.as_str() {
            "escape" => input.update(cx, |input, cx| input.set_value("", window, cx)),
            "down" if count > 0 => self.highlight(id, (at + 1) % count, cx),
            "up" if count > 0 => self.highlight(id, (at + count - 1) % count, cx),
            "down" | "up" => {}
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Opens a recently closed tab in the home screen's place. A split has
    /// room for its folder alone.
    fn reopen_from_home(
        &mut self,
        record: &ClosedTabRecord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_closing(window, cx);
        if !self.home_alone(cx) {
            self.navigate_active(record.tab.active_path(), cx);
            return;
        }
        let Some(closed) = AppState::take_closed(cx, |stack| stack.take(record)) else {
            return;
        };
        let home = self.model.active_tab().id;
        let start = &self.active_pane().read(cx).state;
        let start = (start.path().to_string(), start.at_home().map(String::from));
        let in_place = !record.from_closed_window;
        self.reopen(closed, window, cx);
        // Back leads from the folder to the screen it was opened from.
        if let ((at, Some(from)), [id], true) =
            (start, &self.model.active_tab().panes()[..], in_place)
        {
            self.panes[id].update(cx, |p, _| p.state.start_at_home(&at, from));
        }
        self.close_home_tab(in_place.then_some(home), window, cx);
    }

    /// Closes the tab of the home screen something was opened from.
    pub(super) fn close_home_tab(
        &mut self,
        home: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = home.and_then(|home| self.model.tabs().iter().position(|t| t.id == home));
        if let Some(index) = index {
            self.close_tab_at(index, window, cx);
        }
    }

    pub(super) fn render_home(
        &self,
        id: PaneId,
        tk: &Tokens,
        lt: &LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (query, input, at, room, scroll) = {
            let home = self.panes.get(&id)?.read(cx).home.as_ref()?;
            let (input, room) = (home.input.clone(), home.room.clone());
            (
                home.query(cx),
                input,
                home.highlighted,
                room,
                home.scroll.clone(),
            )
        };
        let (width, height) = room.get();
        let width = (width - 2. * MARGIN).min(WIDTH);
        let list = Rows {
            tk,
            pane: id,
            style: &lt.sidebar_style,
        };
        let below = if query.is_empty() {
            self.render_places(&list, width, window, cx)
        } else {
            render_results(&list, &query, at, width, window, cx)
        };
        let column = div()
            .id("home-column")
            .test_support()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .max_w(tk.px(WIDTH))
            .child(search_field(&input, &lt.address_bar, tk, cx))
            .child(below);
        let scale = tk.scale;
        let measure = canvas(
            move |b, window, _| {
                let now = (
                    f32::from(b.size.width) / scale,
                    f32::from(b.size.height) / scale,
                );
                if room.replace(now) != now {
                    crate::ui::redraw_after_frame(window);
                }
            },
            |_, _, _, _| {},
        );
        let screen = div()
            .id("home")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .flex()
            .flex_col()
            .items_center()
            .px(tk.px(MARGIN))
            .pt(tk.px(top(height)))
            .pb(tk.px(BOTTOM))
            .child(column);
        Some(
            div()
                .relative()
                .size_full()
                .capture_any_mouse_down(
                    cx.listener(move |ws, _, window, cx| ws.activate_pane(id, window, cx)),
                )
                .capture_key_down(
                    cx.listener(move |ws, e, window, cx| ws.home_key(id, e, window, cx)),
                )
                .child(measure.absolute().size_full())
                .child(crate::ui::scrollbar::with_vertical(
                    screen,
                    "home-vbar",
                    &scroll,
                    tk,
                ))
                .into_any_element(),
        )
    }

    /// The sidebar's entries, over the recent folders and the closed tabs.
    fn render_places(
        &self,
        list: &Rows,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = list.tk;
        let beside = width >= BESIDE;
        let state = AppState::get(cx);
        let entries: Vec<Row> = sidebar::sections(state, AppState::now_ms())
            .into_iter()
            .filter(|s| s.title != "Recent")
            .flat_map(|s| s.rows)
            .collect();
        let columns = tile_columns(entries.len(), width);
        let count = state.settings.recent_items_count;
        let closed = state.closed_tabs.latest_by_folder(count);
        let closed_at: HashSet<String> = (closed.iter())
            .map(|r| paths::directory_key(r.tab.active_path()))
            .collect();
        // As many as the sidebar lists, without what the other list has.
        let recent: Vec<String> = state
            .store
            .recent_folders(
                &state.home,
                Some(crate::model::trash::LOCATION),
                AppState::now_ms(),
                count + closed.len(),
            )
            .into_iter()
            .filter(|p| !closed_at.contains(&paths::directory_key(p)))
            .take(count)
            .collect();
        let home = state.home.clone();
        let tiles: Vec<AnyElement> = (entries.iter().enumerate())
            .map(|(i, row)| list.tile(i, row, window, cx))
            .collect();
        let recent: Vec<AnyElement> = (recent.into_iter().enumerate())
            .map(|(i, path)| {
                let to = path.clone();
                let press =
                    keyed::press(cx, move |ws: &mut Self, _, cx| ws.navigate_active(&to, cx));
                let name = folder_title(&path, cx);
                list.row(("home-recent", i), name, (&path, &home), press, window, cx)
            })
            .collect();
        let closed: Vec<AnyElement> = (closed.into_iter().enumerate())
            .map(|(i, record)| {
                let path = record.tab.active_path().to_string();
                let named = record.tab.name.clone();
                let name = named.unwrap_or_else(|| folder_title(&path, cx));
                let press = keyed::press(cx, move |ws: &mut Self, w, cx| {
                    ws.reopen_from_home(&record, w, cx)
                });
                list.row(("home-closed", i), name, (&path, &home), press, window, cx)
            })
            .collect();
        let lists = [("Recent", recent), ("Recently closed", closed)];
        let lists = lists.into_iter().filter(|(_, rows)| !rows.is_empty());
        div()
            .flex()
            .flex_col()
            .gap(tk.px(GAP))
            .pt(tk.px(GAP))
            .child(
                div()
                    .id("home-places")
                    .test_support()
                    .grid()
                    .grid_cols(columns as u16)
                    .children(tiles),
            )
            .child(
                div()
                    .flex()
                    .when(!beside, |d| d.flex_col())
                    .gap(tk.px(GAP))
                    .children(lists.map(|(title, rows)| {
                        div()
                            .when(beside, |d| d.flex_1())
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(list.heading(title))
                            .children(rows)
                    })),
            )
            .into_any_element()
    }
}

/// How the screen's icons and rows are drawn.
struct Rows<'a> {
    tk: &'a Tokens,
    pane: PaneId,
    style: &'a SidebarStyle,
}

impl Rows<'_> {
    /// A list's title, as the sidebar sets its own.
    fn heading(&self, title: &'static str) -> impl IntoElement {
        let (tk, style) = (self.tk, self.style);
        let color = match style.section_color {
            Some(color) => theme::hsla(color),
            None => tk.c(|t| t.text_tertiary),
        };
        let title = match style.section_caps {
            true => title.to_uppercase(),
            false => title.to_string(),
        };
        div()
            .flex_none()
            .h(tk.px(HEADING))
            .px(tk.px(8.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(tk.text_px(style.section_font_size))
            .when(style.section_bold, |d| d.font_weight(FontWeight::SEMIBOLD))
            .text_color(color)
            .child(title.clone().test_text(title))
    }

    /// `el` as a control that shows `path` under the pointer.
    fn pressable(
        &self,
        el: Stateful<Div>,
        id: SharedString,
        press: keyed::Press,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let tk = self.tk;
        let hover = tk.c(|t| t.hover.over(t.background));
        let el = el
            .test_support()
            .relative()
            .rounded(tk.radius(self.style.item_radius))
            .cursor_pointer()
            .hover(move |s| s.bg(hover));
        let stop = keyed::Stop {
            // Two panes can show the same rows.
            id: format!("{}-{id}", self.pane).into(),
            radius: tk.px(self.style.item_radius),
            keys: keyed::Keys::Button,
            click: true,
        };
        keyed::control(el, stop, press, tk, window, cx).into_any_element()
    }

    /// One line of a list: a folder's icon, `name`, and the folder it is in.
    fn row(
        &self,
        (list, i): (&str, usize),
        name: String,
        (path, home): (&str, &str),
        press: keyed::Press,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let id = SharedString::from(format!("{list}-{i}"));
        let within = paths::parent(path).map(|p| match p == home {
            true => "Home".to_string(),
            false => folder_title(&p, cx),
        });
        let el = self.line(id.clone(), name, path, within, cx);
        self.pressable(el, id, press, window, cx)
    }

    /// A folder's icon and `name`, then in what room is left, where it is.
    fn line(
        &self,
        id: SharedString,
        name: String,
        path: &str,
        within: Option<String>,
        cx: &App,
    ) -> Stateful<Div> {
        let tk = self.tk;
        let name_of = paths::basename(path);
        let icon = entry_icon(tk, name_of, true, false, false, ROW_ICON, cx);
        div()
            .id(id)
            .gtk_tooltip(wire::display(path))
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(9.))
            .h(tk.px(ROW))
            .px(tk.px(8.))
            .text_size(tk.text_px(13.))
            .child(icon)
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name.clone().test_text(name)),
            )
            .children(within.map(|within| {
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(within.clone().test_text(within))
            }))
    }

    /// `row`'s icon as a folder's tiles draw theirs: the pack's own folder,
    /// and for what is no folder a solid picture, or in a pack of outlines
    /// (or one with its own) the glyph.
    fn picture(&self, row: &Row, cx: &App) -> AnyElement {
        let tk = self.tk;
        let size = tile_layout(ThumbnailSize::Small).icon();
        let folder = |name: &str| entry_icon(tk, name, true, false, false, size, cx);
        let solid = !tk.icon_pack.outlines_folders() && tk.icon_pack != IconPack::Pixel;
        let boxed = |art, side: f32| {
            let art = artwork_image(art, side);
            let el = div().flex().items_center().justify_center();
            el.size(tk.px(size)).child(art).into_any_element()
        };
        if tk.icon_pack == IconPack::Pixel {
            // Pixel art at a whole multiple of its grid, as in a folder.
            let own = |p| boxed(picture(p, tk), whole_size(f32::from(tk.px(size))));
            match row.glyph {
                "drive" | "cloud" => return own(Picture::Drive),
                "recycle-bin" => return own(Picture::Trash),
                _ => {}
            }
        }
        let (name, color) = match row.glyph {
            "drive" | "cloud" if solid => ("drive-solid", tk.t.folder),
            "recycle-bin" if solid => ("recycle-bin-solid", tk.t.folder),
            "bookmark-group" if solid => ("bookmark-group-solid", tk.t.folder),
            name @ ("drive" | "cloud" | "recycle-bin" | "bookmark-group" | "tux") => {
                (name, place_icons::color(name, &tk.t))
            }
            "google-drive" => return folder("Google Drive"),
            _ => return folder(&row.label),
        };
        boxed(glyph(name, color), f32::from(tk.px(size)))
    }

    /// One of the sidebar's entries as a folder's tile: its icon over its
    /// name.
    fn tile(&self, i: usize, row: &Row, window: &mut Window, cx: &mut App) -> AnyElement {
        let tk = self.tk;
        let id = SharedString::from(format!("home-place-{i}"));
        let tip = match &row.mount {
            Some(_) => format!("{} is not mounted. Click to mount it.", row.label),
            None if row.path.is_empty() => row.label.clone(),
            None => wire::display(&row.path),
        };
        let el = div()
            .id(id.clone())
            .gtk_tooltip(tip)
            .min_w_0()
            .h(tk.px(tile_height()))
            .px(tk.px(TILE_PAD.1))
            .py(tk.px(TILE_PAD.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(tk.px(TILE_ICON_GAP))
            .text_size(tk.text_px(13.))
            .line_height(tk.px(TILE_NAME_LINE))
            .child(self.picture(row, cx))
            .child(
                div()
                    .max_w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(row.label.clone().test_text(row.label.clone())),
            );
        self.pressable(el, id, press_row(row), window, cx)
    }
}

/// The folder search: the toolbar's filter field, wider, with the address
/// bar's corners.
fn search_field(
    input: &Entity<InputState>,
    bar: &AddressBar,
    tk: &Tokens,
    cx: &mut App,
) -> impl IntoElement {
    let shape = field::PillBox {
        height: FIELD,
        radius: bar.radius,
        pad_x: 12.,
    };
    let rest = (tk.t.address_bar, tk.t.address_bar_stroke);
    field::pill(
        "home-search",
        shape,
        field::pill_chrome(rest, false, &tk.t),
        tk,
    )
    .test_support()
    .flex_none()
    .gap(tk.px(8.))
    .child(
        Icon::new(IconName::Search)
            .with_size(tk.px(15.))
            .text_color(tk.c(|t| t.text_tertiary)),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .child(field::pill_input(input, tk, cx)),
    )
}

/// The folders a search found, `at` highlighted, each beside where it is.
fn render_results(
    list: &Rows,
    query: &str,
    at: usize,
    width: f32,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let tk = list.tk;
    let hits = found(query, cx);
    let lit = tk.c(|t| t.selection().over(t.background));
    let none = hits.is_empty().then(|| {
        div()
            .px(tk.px(8.))
            .py(tk.px(6.))
            .text_size(tk.text_px(13.))
            .text_color(tk.c(|t| t.text_secondary))
            .child("No folders match".test_text("No folders match"))
    });
    let rows: Vec<AnyElement> = (hits.into_iter().enumerate())
        .map(|(i, hit)| {
            let id = SharedString::from(format!("home-result-{i}"));
            let within = paths::parent(&hit.path).filter(|_| width >= BESIDE);
            let within = within.map(|p| wire::display(&p));
            let name = wire::display(&hit.name);
            let el = list
                .line(id.clone(), name, &hit.path, within, cx)
                .when(i == at, |d| d.bg(lit).aria_selected(true));
            let press = keyed::press(cx, move |ws: &mut WorkspaceView, _, cx| {
                ws.navigate_active(&hit.path, cx)
            });
            list.pressable(el, id, press, window, cx)
        })
        .collect();
    div()
        .id("home-results")
        .test_support()
        .flex()
        .flex_col()
        .pt(tk.px(8.))
        .children(none)
        .children(rows)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{tile_columns, tile_layout, ThumbnailSize};

    #[test]
    fn the_places_fill_their_rows_evenly() {
        let six = 6. * tile_layout(ThumbnailSize::Small).min_width;
        let columns = [0, 1, 6, 7, 8, 12, 13].map(|n| tile_columns(n, six));
        assert_eq!(columns, [1, 1, 6, 4, 4, 6, 5]);
        // Too narrow for one, and before the pane is measured.
        assert_eq!(tile_columns(8, 10.), 1);
        assert_eq!(tile_columns(8, f32::MAX), 8);
    }
}
