//! The home screen a new tab opens on (#2488): a search over the folders the
//! user goes to, the sidebar's entries as icons, and the recent folders
//! beside the recently closed tabs. A new pane opens on one too. The pane
//! behind it has loaded no folder: opening one ends the screen
//! (`PaneView::leave_home`), and so does `ensure_loaded`, which opens the
//! folder it came from.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::component::input::Input;

use super::*;
use crate::domain::quick_open::{match_folders, Hit, RecentEntry};
use crate::ui::icons::entry_icon;
use crate::ui::sidebar::{press_row, row_picture, Row};

/// What a tab on its home screen is called.
pub(super) const TITLE: &str = "New tab";
/// What a pane of a split on its home screen is called.
pub(super) const PANE_TITLE: &str = "New pane";
/// Folders a search lists.
const RESULTS: usize = 10;
/// The screen's width, and an icon's least, in design px.
const WIDTH: f32 = 528.;
const TILE: f32 = 66.;
/// Icons in one row of a wide enough window.
const TILES: usize = 8;
/// The least column with room for two things side by side: the two lists,
/// or a folder's name and where it is.
const BESIDE: f32 = 320.;
/// The room at each side of the column.
const MARGIN: f32 = 16.;

/// The home screen's own state: the query and the result Enter opens.
pub struct Home {
    /// The folder the tab or pane was opened from. The pane itself stands
    /// at the user's home folder, so that nothing that goes by its path
    /// acts on a folder that is out of sight.
    pub(in crate::ui) from: String,
    input: Entity<InputState>,
    highlighted: usize,
    /// The pane's size as last drawn, in design px.
    room: Rc<Cell<(f32, f32)>>,
    _typed: Subscription,
}

impl Home {
    fn new(
        pane: PaneId,
        from: String,
        window: &mut Window,
        cx: &mut Context<WorkspaceView>,
    ) -> Self {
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
            from,
            input,
            highlighted: 0,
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
        .chain(system.map(|(_, path, _)| path))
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

    /// Whether the active tab is a home screen and nothing else. A pane that
    /// is closing no longer counts.
    pub(super) fn home_alone(&self, cx: &App) -> bool {
        self.at_home(cx) && self.staying(self.model.active_tab()).panes().len() == 1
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
        let (state, from) = {
            let source = self.active_pane().read(cx);
            let from = match &source.home {
                Some(home) => home.from.clone(),
                None => source.state.path().to_string(),
            };
            (
                PaneState::split_at(&source.state, &AppState::get(cx).home),
                from,
            )
        };
        let id = self.alloc_pane();
        self.insert_home_pane(id, state, from, window, cx);
        id
    }

    /// Pane `id` on the home screen, its `state` one at the user's home
    /// folder.
    pub(super) fn insert_home_pane(
        &mut self,
        id: PaneId,
        state: PaneState,
        from: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.insert_pane(id, state, false, window, cx);
        let home = Home::new(id, from, window, cx);
        pane.update(cx, |p, _| p.home = Some(home));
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
        let (query, at, from) = (home.query(cx), home.highlighted, home.from.clone());
        if query.is_empty() {
            pane.update(cx, |p, cx| p.navigate_exact(&from, cx));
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
        let in_place = !record.from_closed_window;
        self.reopen(closed, window, cx);
        let index = self.model.tabs().iter().position(|t| t.id == home);
        if let Some(index) = index.filter(|_| in_place) {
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
        let (query, input, at, room) = {
            let home = self.panes.get(&id)?.read(cx).home.as_ref()?;
            let (input, room) = (home.input.clone(), home.room.clone());
            (home.query(cx), input, home.highlighted, room)
        };
        let (width, height) = room.get();
        let width = (width - 2. * MARGIN).min(WIDTH);
        let list = Rows {
            tk,
            pane: id,
            radius: lt.sidebar_style.item_radius,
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
            .child(search_field(&input, id == self.model.active_pane(), tk))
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
            .flex()
            .flex_col()
            .items_center()
            .px(tk.px(MARGIN))
            .pt(tk.px((height * 0.13).clamp(16., 104.)))
            .pb(tk.px(16.))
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
                .child(screen)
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
        let columns = ((width / TILE) as usize).clamp(1, TILES);
        let beside = width >= BESIDE;
        let state = AppState::get(cx);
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
        let entries: Vec<Row> = sidebar::sections(state, AppState::now_ms())
            .into_iter()
            .filter(|s| s.title != "Recent")
            .flat_map(|s| s.rows)
            .collect();
        let columns = columns.min(entries.len()).max(1);
        let tiles: Vec<AnyElement> = (entries.iter().enumerate())
            .map(|(i, row)| list.tile(i, row, window, cx))
            .collect();
        let recent: Vec<AnyElement> = (recent.into_iter().enumerate())
            .map(|(i, path)| {
                let to = path.clone();
                let press =
                    keyed::press(cx, move |ws: &mut Self, _, cx| ws.navigate_active(&to, cx));
                let name = wire::display(&paths::tab_title(&path));
                list.row(("home-recent", i), name, &path, press, window, cx)
            })
            .collect();
        let closed: Vec<AnyElement> = (closed.into_iter().enumerate())
            .map(|(i, record)| {
                let path = record.tab.active_path().to_string();
                let named = record.tab.name.clone();
                let name = named.unwrap_or_else(|| wire::display(&paths::tab_title(&path)));
                let press = keyed::press(cx, move |ws: &mut Self, w, cx| {
                    ws.reopen_from_home(&record, w, cx)
                });
                list.row(("home-closed", i), name, &path, press, window, cx)
            })
            .collect();
        let lists = [("Recent", recent), ("Recently closed", closed)];
        let lists = lists.into_iter().filter(|(_, rows)| !rows.is_empty());
        div()
            .flex()
            .flex_col()
            .gap(tk.px(16.))
            .pt(tk.px(16.))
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
                    .gap(tk.px(16.))
                    .children(lists.map(|(title, rows)| {
                        div()
                            .when(beside, |d| d.flex_1())
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px(tk.px(10.))
                                    .pb(tk.px(5.))
                                    .text_size(tk.text_px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tk.c(|t| t.text_tertiary))
                                    .child(title.test_text(title)),
                            )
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
    radius: f32,
}

impl Rows<'_> {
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
            .rounded(tk.radius(self.radius))
            .cursor_pointer()
            .hover(move |s| s.bg(hover));
        let stop = keyed::Stop {
            // Two panes can show the same rows.
            id: format!("{}-{id}", self.pane).into(),
            radius: tk.px(self.radius),
            keys: keyed::Keys::Button,
            click: true,
        };
        keyed::control(el, stop, press, tk, window, cx).into_any_element()
    }

    /// One line of a list: a folder's icon and `name`.
    fn row(
        &self,
        (list, i): (&str, usize),
        name: String,
        path: &str,
        press: keyed::Press,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let id = SharedString::from(format!("{list}-{i}"));
        let el = self.line(id.clone(), name, path, cx);
        self.pressable(el, id, press, window, cx)
    }

    fn line(&self, id: SharedString, name: String, path: &str, cx: &App) -> Stateful<Div> {
        let tk = self.tk;
        let icon = entry_icon(tk, paths::basename(path), true, false, false, 16., cx);
        div()
            .id(id)
            .gtk_tooltip(wire::display(path))
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(9.))
            .h(tk.px(28.))
            .px(tk.px(10.))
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
    }

    /// One of the sidebar's entries: its icon over its name.
    fn tile(&self, i: usize, row: &Row, window: &mut Window, cx: &mut App) -> AnyElement {
        let tk = self.tk;
        let id = SharedString::from(format!("home-place-{i}"));
        let color = row.color.unwrap_or(tk.t.folder);
        let tip = match &row.mount {
            Some(_) => format!("{} is not mounted. Click to mount it.", row.label),
            None if row.path.is_empty() => row.label.clone(),
            None => wire::display(&row.path),
        };
        let el = div()
            .id(id.clone())
            .gtk_tooltip(tip)
            .min_w_0()
            .h(tk.px(54.))
            .px(tk.px(2.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(tk.px(5.))
            .text_size(tk.text_px(11.))
            .line_height(tk.px(14.))
            .text_color(tk.c(|t| t.text_secondary))
            .child(row_picture(row, color, 20., tk, cx))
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

fn search_field(input: &Entity<InputState>, active: bool, tk: &Tokens) -> impl IntoElement {
    div()
        .id("home-search")
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(tk.px(10.))
        .h(tk.px(38.))
        .px(tk.px(14.))
        .rounded(tk.radius(19.))
        .bg(tk.c(|t| t.card.over(t.background)))
        .border_1()
        .border_color(match active {
            true => tk.c(|t| t.accent),
            false => tk.c(|t| t.divider.over(t.background)),
        })
        .child(
            Icon::new(IconName::Search)
                .with_size(tk.px(16.))
                .text_color(tk.c(|t| t.text_tertiary)),
        )
        .child(
            div().flex_1().min_w_0().child(
                Input::new(input)
                    .appearance(false)
                    .cleanable(false)
                    .px(px(0.))
                    .py(px(0.))
                    .text_size(tk.text_px(14.)),
            ),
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
            .px(tk.px(10.))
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
                .line(id.clone(), name, &hit.path, cx)
                .when(i == at, |d| d.bg(lit).aria_selected(true))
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
                }));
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
