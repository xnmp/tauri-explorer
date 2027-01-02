//! Folder Peek in the pane view (#1238): keeps the model's capability in step
//! with the setting, view and location, runs the open folders' scans and
//! watches, and draws the carets, guides, status rows and Open action every
//! view shares. The tree itself is `model::peek`.

use std::collections::HashMap;

use crate::ui::tooltip::TooltipExt as _;
use explorer_core::OsVfs;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{load_error, PaneEvent, PaneView, ToastKind};
use crate::domain::commands::CommandId;
use crate::domain::folder_peek::{self, BranchEnd, PeekCapability, PeekRow};
use crate::domain::list_flow::{self, GripKey};
use crate::domain::navigation::ViewMode;
use crate::domain::wire::native;
use crate::model::folders::FolderLoad;
use crate::model::peek::filter_walk;
use crate::model::trash;
use crate::ui::a11y_probe::probe;
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::theme::Tokens;
use crate::ui::watch_slot::{self, WatchSlot};

/// Debounce for a watched peek's or Miller column's re-read (the WebView's
/// 150 ms for both).
const FOLDER_REFRESH_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

#[derive(Default)]
pub(super) struct PanePeek {
    /// Watches of the folders the open peeks (up to the watch cap) and the
    /// Miller columns show: one set, so a folder both show is watched once.
    pub(super) watches: HashMap<String, WatchSlot>,
    refreshes: HashMap<String, Task<()>>,
    /// The pending "Loading…" wake-up and when it is due.
    tick: Option<(std::time::Instant, Task<()>)>,
    /// The row under the pointer (caret-less rows show Open on hover).
    pub hovered: Option<String>,
    /// The stacked Tiles panel whose ribbon is under the pointer: its
    /// outline is emphasized (`TilePanelOutlines.svelte`'s ribbon hit).
    pub ribbon_hot: Option<String>,
    /// List card content offsets (CSS px), per folder.
    pub card_scroll: std::cell::RefCell<HashMap<String, std::rc::Rc<std::cell::Cell<f32>>>>,
    /// A List card grip drag: folder, start rows, start y, preview rows.
    pub grip: Option<Grip>,
    /// The classic List's column count as last drawn (Folder Peek off).
    pub classic_columns: Option<usize>,
    /// The column flow's sub-pixel wheel remainder (`listWheelStep`).
    pub wheel_carry: f32,
    /// Tiles with panels: the grid's own scroll and each panel's offset.
    pub tiles_scroll: ScrollHandle,
    pub panel_scroll: HashMap<String, f32>,
    /// Each open peek's grip is a Tab stop of its own (a WAI movable
    /// separator, `ListCardGrip.svelte`, `TilePanelGrip.svelte`); handles
    /// live while their folder is open.
    grip_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Grip {
    pub path: String,
    pub start_rows: usize,
    pub start_y: f32,
    pub rows: usize,
    pub limit: usize,
    pub content: usize,
}

/// A view's caret box and the slot that holds it before the icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CaretGeometry {
    /// The caret button (width, height).
    pub caret: (f32, f32),
    /// The slot (width, right margin) ahead of the icon.
    pub slot: (f32, f32),
    /// Indent per depth level.
    pub indent: f32,
    /// The hover Open action's right margin: Details keeps it 4px inside
    /// the Name column (`FileItem.svelte` `.caretless .peek-open`), List
    /// puts it on the row's padding edge (`ListColumnsView.svelte`, #1359).
    pub open_margin: f32,
}

impl CaretGeometry {
    /// Details: a 22×24 caret in a 22px slot with -10px margin, 22px levels.
    pub const DETAILS: Self = Self {
        caret: (22.0, 24.0),
        slot: (22.0, -10.0),
        indent: folder_peek::DETAILS_INDENT,
        open_margin: 4.0,
    };
    /// List: a 14×20 caret; carets move the name 16px right, 16px levels.
    pub const LIST: Self = Self {
        caret: (14.0, 20.0),
        slot: (14.0, -8.0),
        indent: folder_peek::LIST_INDENT,
        open_margin: 0.0,
    };
}

impl PanePeek {
    /// `path`'s grip focus handle, a Tab stop.
    pub fn grip_focus(&self, path: &str, cx: &mut App) -> FocusHandle {
        self.grip_focus
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// Forgets the grips of folders no longer open.
    fn retain_grips(&self, open: impl Fn(&str) -> bool) {
        self.grip_focus.borrow_mut().retain(|p, _| open(p));
    }
}

impl PaneView {
    /// The capability this pane has now (`peekCapability`).
    pub(super) fn wanted_capability(&self, cx: &App) -> PeekCapability {
        let settings = &AppState::get(cx).settings;
        folder_peek::peek_capability(
            settings.folder_peek,
            !trash::is_location(self.state.path()) && !self.state.shows_file_view(),
            self.state.view,
        )
    }

    pub fn carets_shown(&self, cx: &App) -> bool {
        AppState::get(cx).settings.folder_peek_carets
    }

    /// Applies the capability and starts whatever the open peeks need.
    pub(super) fn sync_peek(&mut self, cx: &mut Context<Self>) {
        let capability = self.wanted_capability(cx);
        self.state.set_capability(capability);
        // Folder Peek off draws the classic List grid.
        self.peek.classic_columns =
            (!AppState::get(cx).settings.folder_peek).then(|| self.classic_list_columns(cx));
        self.pump_peeks(cx);
    }

    /// Starts scans for reachable open folders, the filter's walk, and
    /// keeps watches on the newest open folders.
    pub(super) fn pump_peeks(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let loads = self.state.peek_loads(now);
        // Watched before read (`update_folder_watches`).
        for load in self.update_folder_watches(loads, cx) {
            self.spawn_folder_read(load, cx);
        }
        self.prune_peek_git();
        let state = &self.state;
        self.peek.retain_grips(|p| state.is_expanded(p));
        self.arm_loading_tick(cx);
        self.request_filter_scan(cx);
    }

    /// Reads a folder into the pane's folder cache (`model::folders`): an
    /// open peek or a Miller column. Whichever view asked, its landing
    /// updates every view that shows the folder. A watched folder is read
    /// once its watch registered (or was refused), so a change after the
    /// read starts is heard (the WebView's `miller-columns` awaits
    /// `watching.ready`, `pane-peek-watch` reads after `owner.update`).
    pub(super) fn spawn_folder_read(&mut self, load: FolderLoad, cx: &mut Context<Self>) {
        let path = load.path.clone();
        let latency = AppState::get(cx).listing_latency;
        let executor = cx.background_executor().clone();
        let watched = self.peek.watches.get(&path).map(WatchSlot::landed);
        let disk = move || {
            crate::model::pane::read_listing(&path)
                .map(std::sync::Arc::new)
                .map_err(|e| match load_error(e) {
                    crate::model::pane::LoadError::NotFound => "Folder not found".to_string(),
                    crate::model::pane::LoadError::Other(m) => m,
                })
        };
        cx.spawn(async move |this, cx| {
            if let Some(watched) = watched {
                watched.await;
            }
            let Ok(disk) = this.update(cx, |_, cx| AppState::spawn_blocking(cx, disk)) else {
                return;
            };
            let result = disk.await;
            if !latency.is_zero() {
                executor.timer(latency).await;
            }
            this.update(cx, |this, cx| {
                if this.state.folder_landed(&load, result) {
                    this.resolve_pending_select();
                    if this.state.peek.is_open(&load.path) {
                        this.refresh_peek_git(&load.path, cx);
                    }
                    this.miller_landed(&load.path, cx);
                    this.pump_peeks(cx);
                    this.trim_folders();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The first press on a folder row reads it into the folder cache: a
    /// double-click's second press follows 100-200 ms later, far longer
    /// than a read, so the folder it opens draws at once (USER-6).
    pub(super) fn prefetch_folder(&mut self, pos: usize, cx: &mut Context<Self>) {
        let Some(row) = self.state.row(pos).filter(|r| r.is_dir()) else {
            return;
        };
        let path = row.path_wire();
        // A trashed folder is no folder to read (`trash://<id>`).
        if self.in_bin() {
            return;
        }
        let now = cx.background_executor().now();
        if let Some(load) = self.state.folders.want(&path, now) {
            self.spawn_folder_read(load, cx);
        }
    }

    /// Forgets `path`'s cached listing (a change heard for it) unless a view
    /// shows it: a folder nobody shows is never drawn from a known-stale
    /// listing.
    pub(super) fn release_folder(&mut self, path: &str) {
        let in_view = path == self.state.path()
            || self.state.peek.is_open(path)
            || self.miller.listings.shown().iter().any(|c| c == path);
        if !in_view {
            self.state.folders.forget(path);
        }
    }

    /// This app changed `dir`: a rename, move or trash in it takes the
    /// folders below, so their cached listings out of view go too.
    pub(super) fn release_within(&mut self, dir: &str) {
        let here = self.state.path().to_string();
        let (peek, columns) = (&self.state.peek, self.miller.listings.shown());
        self.state.folders.forget_within(dir, |p| {
            p == here || peek.is_open(p) || columns.iter().any(|c| c == p)
        });
    }

    /// Bounds the pane's folder cache, keeping every folder in view.
    pub(super) fn trim_folders(&mut self) {
        let columns = self.miller.listings.shown().to_vec();
        self.state.trim_folders(|p| columns.iter().any(|c| c == p));
    }

    /// Wakes when the next pending scan's 150 ms delay ends, so its
    /// "Loading…" row appears then; re-arms while others are still quiet.
    fn arm_loading_tick(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(due) = self
            .state
            .peek
            .next_loading_reveal(&self.state.folders, now)
        else {
            return;
        };
        if self.peek.tick.as_ref().is_some_and(|(at, _)| *at <= due) {
            return;
        }
        let timer = cx.background_executor().timer(due - now);
        self.peek.tick = Some((
            due,
            cx.spawn(async move |this, cx| {
                timer.await;
                this.update(cx, |this, cx| {
                    this.peek.tick = None;
                    let now = cx.background_executor().now();
                    this.state.peek_tick(now);
                    this.arm_loading_tick(cx);
                    cx.notify();
                })
                .ok();
            }),
        ));
    }

    fn request_filter_scan(&mut self, cx: &mut Context<Self>) {
        if (self.state.capability() == PeekCapability::None && !self.state.shows_results())
            || self.state.filter().trim().is_empty()
            || self.state.listing().is_none()
        {
            return;
        }
        let root = self.state.path().to_string();
        let Some(request) = self.state.peek.filter_scan_request(&root) else {
            return;
        };
        let task = AppState::spawn_blocking(cx, move || filter_walk(&OsVfs, &request.path));
        cx.spawn(async move |this, cx| {
            let listings = task.await;
            this.update(cx, |this, cx| {
                if this.state.apply_filter_scan(request.ticket, listings) {
                    this.pump_peeks(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Watches exactly the folders the Miller columns (A:056) and the
    /// watched peeks show, and returns `loads` with a read of every folder
    /// watched anew that `loads` does not read: a read started before its
    /// folder's watch could miss a change (a peek taking a watch another
    /// peek let go, a column whose folder a peek was reading). The caller
    /// spawns them all after this, so each awaits its watch
    /// (`spawn_folder_read`). A folder already being read (a press's read
    /// before its peek or column opens, USER-6) is not read anew: that read
    /// shows, and the watch reads again when it lands. So does a refused
    /// watch, asked for again at every update, so a watch the platform
    /// keeps refusing never loops with its own read landing.
    pub(super) fn update_folder_watches(
        &mut self,
        mut loads: Vec<FolderLoad>,
        cx: &mut Context<Self>,
    ) -> Vec<FolderLoad> {
        let mut wanted = self.miller.listings.shown().to_vec();
        for path in self.state.peek_watch_targets() {
            if !wanted.contains(&path) {
                wanted.push(path);
            }
        }
        let refused: Vec<String> = (self.peek.watches.iter())
            .filter(|(_, slot)| slot.refused())
            .map(|(path, _)| path.clone())
            .collect();
        let watcher = AppState::get(cx).watcher.clone();
        let now = cx.background_executor().now();
        let folders = &mut self.state.folders;
        watch_slot::reconcile(&mut self.peek.watches, wanted, |path| {
            let registration =
                AppState::spawn_registration(cx, watcher.registration(&native(path)));
            let fresh = !refused.iter().any(|p| p == path);
            if fresh && !loads.iter().any(|l| l.path == path) {
                folders.mark_stale(path);
                loads.extend(folders.want(path, now));
            }
            let landing = match fresh && loads.iter().any(|l| l.path == path) {
                true => watch_slot::Landing::Quiet,
                false => watch_slot::Landing::Changed,
            };
            let path = path.to_string();
            let debounce = std::time::Duration::ZERO;
            WatchSlot::listen(registration, debounce, landing, cx, move |this, cx| {
                if this.miller.listings.shown().contains(&path) {
                    this.miller_watch_event(&path, cx);
                } else {
                    this.folder_changed(&path, cx);
                }
            })
        });
        loads
    }

    /// A watched peek or Miller column changed on disk (or, for a peek, in
    /// this app): it is read again shortly. One debounce for both views;
    /// by the time it runs the folder may have left view, and then it is
    /// forgotten instead.
    pub(super) fn folder_changed(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.peek.refreshes.contains_key(path) {
            return;
        }
        let timer = cx.background_executor().timer(FOLDER_REFRESH_DELAY);
        let owned = path.to_string();
        let task = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                this.peek.refreshes.remove(&owned);
                this.state.folders.mark_stale(&owned);
                this.miller_changed(&owned, cx);
                this.pump_peeks(cx);
            })
            .ok();
        });
        self.peek.refreshes.insert(path.to_string(), task);
    }

    /// Opens or closes a folder's peek (caret, click, command).
    /// Tiles keeps the toggled row in place and reveals the opened panel
    /// (`tile_anchor`); the others reveal the cursor if it is there (#2680).
    pub fn toggle_peek(&mut self, path: &str, cx: &mut Context<Self>) {
        self.before_peek_change();
        if !self.state.toggle_peek(path) {
            self.peek.card_scroll.borrow_mut().remove(path);
        }
        self.note_peek_change(path, true);
        self.pump_peeks(cx);
        let list = self.state.drawn_view() != ViewMode::Tiles;
        if list && self.state.selection.cursor() == Some(path) {
            self.reveal_cursor();
        }
        cx.notify();
    }

    /// A click on a lineage group row: opens or closes the group and
    /// previews it (`LineageGroupRow.svelte`: `togglePeek`, then
    /// `showLineageGroupPreview`).
    pub fn toggle_lineage_group(&mut self, key: &str, cx: &mut Context<Self>) {
        cx.emit(PaneEvent::Activated);
        self.toggle_peek(key, cx);
        self.state.show_lineage_group_preview(key);
        cx.notify();
    }

    pub fn collapse_all_peeks(&mut self, cx: &mut Context<Self>) {
        self.before_peek_change();
        self.state.collapse_all_peeks();
        let root = self.state.path().to_string();
        self.note_peek_change(&root, true);
        self.peek.card_scroll.borrow_mut().clear();
        self.pump_peeks(cx);
        if self.state.drawn_view() != ViewMode::Tiles {
            self.reveal_cursor();
        }
        cx.notify();
    }

    /// Clear Selection (`escapeSelectionOrPeek`): clears the selection
    /// first, then closes the peek holding the cursor (two-step Escape).
    /// An open filter is not its business: Escape closes that as a window
    /// surface key before any command (`domain::window_keys`).
    pub(super) fn escape(&mut self, cx: &mut Context<Self>) {
        if !self.state.selection.is_empty() {
            self.state.selection.clear();
        } else if let Some(folder) = self.state.peek_escape_target() {
            self.toggle_peek(&folder, cx);
            self.state.selection.set_cursor(folder);
        }
    }

    /// A refused caret-less folder double-click explains Open (#1298),
    /// at most once a minute (#1307).
    pub(super) fn caretless_notice(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if !cx.global_mut::<AppState>().peek_notice.admit(now) {
            return;
        }
        let shortcut = crate::ui::menus::hint(cx)(CommandId::OpenSelected);
        cx.emit(PaneEvent::Toast(
            ToastKind::Info,
            folder_peek::caretless_double_click_notice(shortcut.as_deref()),
        ));
    }

    /// Paths selected before a scan that may list them later (a rename
    /// inside a peek) are selected once they appear.
    pub(super) fn resolve_pending_select(&mut self) {
        if self.pending_select.is_empty() {
            return;
        }
        let (listed, waiting): (Vec<String>, Vec<String>) =
            std::mem::take(&mut self.pending_select)
                .into_iter()
                .partition(|p| self.state.position_of(p).is_some());
        if !listed.is_empty() {
            self.state.selection.select_paths(listed);
            self.reveal_cursor();
        }
        // Keep waiting only for children of open peeks.
        self.pending_select = waiting
            .into_iter()
            .filter(|p| {
                crate::domain::paths::parent(p)
                    .is_some_and(|parent| self.state.is_expanded(&parent))
            })
            .collect();
    }

    /// Gives `el`, a control inside a row, the press the row then never
    /// sees: it focuses the pane and `act`s.
    pub(super) fn own_press<E: InteractiveElement>(
        el: E,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> E {
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.focus.focus(window, cx);
                cx.emit(PaneEvent::Activated);
                act(this, cx);
            }),
        )
    }

    /// The caret (`.peek-caret`): a pointer affordance that toggles only its
    /// branch, keeps the selection and is never a tab stop.
    pub(super) fn caret(
        &self,
        path: &str,
        expanded: bool,
        geometry: CaretGeometry,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = path.to_string();
        let hover = tk.c(|t| t.pressed);
        let label = format!(
            "{} {}",
            if expanded { "Collapse" } else { "Expand" },
            crate::domain::paths::basename(path)
        );
        let el = div()
            .id(SharedString::from(format!("caret-{path}")))
            .test_support()
            .flex_none()
            .w(tk.px(geometry.caret.0))
            .h(tk.px(geometry.caret.1))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(tk.c(|t| t.text_secondary))
            .gtk_tooltip(label.clone())
            .map(|d| match &tk.bevel {
                Some(b) => d.child(bevel::fold_box(expanded, bevel::FOLD, b, tk)),
                None => d.hover(move |s| s.bg(hover)).child(
                    Icon::new(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .with_size(tk.px(10.)),
                ),
            });
        Self::own_press(el, cx, move |this, cx| this.toggle_peek(&target, cx)).into_any_element()
    }

    /// The hover Open action of a caret-less folder row (#1316).
    pub(super) fn open_action(
        &self,
        path: &str,
        margin_right: f32,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = path.to_string();
        let hover = tk.c(|t| t.pressed);
        let label = format!("Open {}", crate::domain::paths::basename(path));
        let el = div()
            .id(SharedString::from(format!("peek-open-{path}")))
            .test_support()
            .flex_none()
            .size(tk.px(22.))
            .ml_auto()
            .mr(tk.px(margin_right))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(tk.c(|t| t.text_secondary))
            .hover(move |s| s.bg(hover))
            .gtk_tooltip(label.clone())
            // `PeekOpenButton.svelte`'s own glyph: an arrow into a bracket.
            .child(
                svg()
                    .data(PEEK_OPEN_GLYPH.as_bytes())
                    .flex_none()
                    .size(tk.px(14.))
                    .text_color(tk.c(|t| t.text_secondary)),
            );
        Self::own_press(el, cx, move |this, cx| this.browse_to(&target, cx)).into_any_element()
    }

    /// Guide lines (`PeekGuides.svelte`): one 1.5px line per open group the
    /// row belongs to, under its folder's caret (or icon), fading from the
    /// accent at the group's top to the divider.
    pub(super) fn guides(
        &self,
        row: usize,
        carets: bool,
        base: f32,
        indent: f32,
        row_height: f32,
        tk: &Tokens,
    ) -> Vec<AnyElement> {
        if tk.bevel.is_some() {
            return self.branches(row, carets, base, indent, tk);
        }
        let Some(tree) = self.state.tree() else {
            return Vec::new();
        };
        tree.rows
            .groups
            .iter()
            .filter(|g| g.start_row <= row && row < g.end_row)
            .map(|g| {
                let height = (g.end_row - g.start_row) as f32 * row_height;
                let into = (row - g.start_row) as f32 * row_height;
                let fade = (height * 0.6).min(64.0);
                let t = ((into + row_height / 2.0) / fade).clamp(0.0, 1.0);
                let color = tk.c(|th| th.accent.mix(th.divider, (1.0 - t) * 100.0));
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(tk.px(base + g.depth as f32 * indent))
                    .w(tk.px(1.5))
                    .bg(color)
                    .into_any_element()
            })
            .collect()
    }

    /// The [`Self::guides`] of a layout with 3D edges: a tree's dotted lines,
    /// down past the group's rows to its last child, and out to each child.
    pub(super) fn branches(
        &self,
        row: usize,
        carets: bool,
        base: f32,
        indent: f32,
        tk: &Tokens,
    ) -> Vec<AnyElement> {
        let Some((tree, b)) = self.state.tree().zip(tk.bevel.as_ref()) else {
            return Vec::new();
        };
        let dot = tk.px(1.);
        let line = |x: f32| div().absolute().left(tk.px(x)).bg(bevel::dots(b, tk));
        let mut out = Vec::new();
        for (depth, end) in folder_peek::branches(&tree.rows, row) {
            let x = base + depth as f32 * indent;
            let down = line(x).top_0().w(dot);
            out.push(match end {
                BranchEnd::Below => down.bottom_0(),
                BranchEnd::Here => down.h(relative(0.5)),
            });
        }
        if let Some(r) = tree.rows.rows.get(row).filter(|r| r.depth() > 0) {
            let x = base + (r.depth() - 1) as f32 * indent;
            // To its fold box, or past where that would be to its icon.
            let reach = match r {
                PeekRow::Entry { can_peek: true, .. } if carets => indent - bevel::FOLD / 2.0,
                PeekRow::LineageGroup { .. } => indent - bevel::FOLD / 2.0,
                // With no room for one, its icon is that much nearer.
                _ if !carets => indent - bevel::FOLD,
                _ => indent + bevel::FOLD / 2.0,
            };
            out.push(line(x).top(relative(0.5)).h(dot).w(tk.px(reach)));
        }
        out.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// A peek's row that is no entry: a status or a lineage group. `at` is
    /// its view row in Details; without one it is a row of the List.
    /// `None` for an entry.
    pub(super) fn peek_note<I>(
        &self,
        note: &PeekRow<I>,
        at: Option<usize>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match note {
            PeekRow::Entry { .. } => None,
            PeekRow::State {
                parent,
                depth,
                message,
            } => Some(self.state_row(at, parent, *depth, message, tk, cx)),
            PeekRow::LineageGroup {
                key,
                depth,
                expanded,
                label,
                count,
                ..
            } => {
                let text = format!("{label} ({count})");
                Some(self.lineage_group_row(at, key, *depth, *expanded, text, tk, cx))
            }
        }
    }

    /// The box [`Self::peek_note`]'s rows share, its text `pad` in at depth
    /// 0: Details' pitched row with its guides, or List's entry box.
    fn note_box(
        &self,
        id: String,
        at: Option<usize>,
        pad: f32,
        depth: usize,
        tk: &Tokens,
        cx: &App,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let metrics = self.state.row_metrics;
        let geometry = match at {
            Some(_) => CaretGeometry::DETAILS,
            None => CaretGeometry::LIST,
        };
        let el = div()
            .id(SharedString::from(id))
            .test_support()
            .w_full()
            .flex()
            .items_center()
            .pl(tk.px(pad + depth as f32 * geometry.indent))
            .text_size(tk.text_px(13.));
        match at {
            Some(row) => el.relative().h_full().children(self.guides(
                row,
                self.carets_shown(cx),
                if self.carets_shown(cx) { 30.0 } else { 26.0 },
                geometry.indent,
                metrics.details_row,
                tk,
            )),
            None => el
                .h(tk.px(metrics.list_entry))
                .my(tk.px((metrics.list_slot - metrics.list_entry) / 2.0))
                .overflow_hidden(),
        }
    }

    /// A Loading / Empty / Error row inside a peek: never selectable.
    fn state_row(
        &self,
        at: Option<usize>,
        parent: &str,
        depth: usize,
        message: &str,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // `.peek-state` and `.list-peek-state`.
        let pad = match (at, self.carets_shown(cx)) {
            (Some(_), true) => 41.0,
            (Some(_), false) => 29.0,
            (None, true) => 27.0,
            (None, false) => 11.0,
        };
        let message = message.to_string();
        let row = self
            .note_box(format!("peek-state-{parent}"), at, pad, depth, tk, cx)
            .aria_label(message.clone())
            .text_color(tk.c(|t| t.text_tertiary))
            .child(message.clone().test_text(message));
        let row = match at {
            // `DetailsView.svelte`: the message is a status, never a tree
            // item.
            Some(_) => row.role(Role::Status),
            // `ListPeekState.svelte`: a never-selected tree item one level
            // below its folder.
            None => row
                .role(Role::TreeItem)
                .aria_level(depth + 1)
                .aria_selected(false),
        };
        let row = self.claim_press(row, cx);
        probe(self.drop_into(row, parent.to_string(), cx)).into_any_element()
    }

    /// A multi-parent lineage group row ("with B", #1431).
    #[allow(clippy::too_many_arguments)]
    fn lineage_group_row(
        &self,
        at: Option<usize>,
        key: &str,
        depth: usize,
        expanded: bool,
        text: String,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, pad, caret) = match at {
            Some(_) => ("details-lineage-group", 21.0, CaretGeometry::DETAILS),
            None => ("lineage-group", 11.0, CaretGeometry::LIST),
        };
        let toggle_key = key.to_string();
        let row = self
            .note_box(format!("{id}-{key}"), at, pad, depth, tk, cx)
            .role(Role::TreeItem)
            .aria_label(text.clone())
            .aria_level(depth + 1)
            .aria_expanded(expanded)
            .aria_selected(false)
            .gap(tk.px(4.0))
            .cursor_pointer()
            .text_color(tk.c(|t| t.text_secondary))
            .child(self.caret(key, expanded, caret, tk, cx))
            .child(text.clone().test_text(text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_lineage_group(&toggle_key, cx);
            }));
        probe(row).into_any_element()
    }

    /// The resize grip of `path`'s List card or Tiles panel: a 52x14 handle
    /// round its `pill`, a Tab stop at `value` within `bounds` that takes the
    /// separator keys. The view places it and gives it its drag.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resize_grip(
        &self,
        id: &str,
        path: &str,
        value: f64,
        bounds: (f64, f64),
        pill: impl IntoElement,
        on_key: impl Fn(&mut Self, GripKey, &mut Context<Self>) + 'static,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        div()
            .id(SharedString::from(format!("{id}-{path}")))
            .test_support()
            .track_focus(&self.peek.grip_focus(path, cx))
            .role(Role::Splitter)
            .aria_label(format!("Resize {}", crate::domain::paths::basename(path)))
            .aria_orientation(Orientation::Horizontal)
            .aria_numeric_value(value)
            .aria_min_numeric_value(bounds.0)
            .aria_max_numeric_value(bounds.1)
            .absolute()
            .w(tk.px(52.))
            .h(tk.px(14.))
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::ResizeUpDown)
            .child(pill)
            // Never a row press, a marquee or a file drag, and focus stays
            // where it was.
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation()
            })
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                let m = &e.keystroke.modifiers;
                if m.control || m.alt || m.shift || m.platform {
                    return;
                }
                if let Some(key) = GripKey::from_key(&e.keystroke.key) {
                    cx.stop_propagation();
                    on_key(this, key, cx);
                }
            }))
    }
}

/// The mask of a List card or Tiles panel (`id`) `height` tall, its
/// `content` scrolled to `top`: an edge with content scrolled past it fades
/// out. GPUI has no alpha mask, so the opaque `surface` fades in over the
/// content instead. A layout with 3D edges cuts the content off plainly.
pub(super) fn scroll_fades(
    id: &str,
    path: &str,
    (content, height, top): (f32, f32, f32),
    surface: Hsla,
    tk: &Tokens,
) -> Vec<AnyElement> {
    if tk.bevel.is_some() {
        return Vec::new();
    }
    let (above, below) = list_flow::scroll_fades(content, height, top);
    [("top", above), ("bottom", below)]
        .into_iter()
        .filter(|(_, fades)| *fades)
        .map(|(edge, _)| {
            let bottom = edge == "bottom";
            div()
                .id(SharedString::from(format!("{id}-{edge}-{path}")))
                .absolute()
                .left_0()
                .right_0()
                .h(tk.px(list_flow::CARD_FADE))
                .when(bottom, |d| d.bottom_0())
                .when(!bottom, |d| d.top_0())
                .bg(linear_gradient(
                    if bottom { 180. } else { 0. },
                    linear_color_stop(surface.opacity(0.), 0.),
                    linear_color_stop(surface, 1.),
                ))
                .test_support()
                .into_any_element()
        })
        .collect()
}

use gpui_kit::base::TestTextExt as _;

/// `PeekOpenButton.svelte`'s icon (16-unit box, 1.4 stroke, round caps).
const PEEK_OPEN_GLYPH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M9 2.5h4v11H9M2.5 8h7M6.5 5l3 3-3 3" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
