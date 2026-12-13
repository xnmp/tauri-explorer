//! The Recycle Bin location (`trash://`, L:863). The sidebar's Recycle Bin
//! row opens it in the pane. It lists the real trash through the platform
//! (`model::trash`) with each item's original location, and restores or
//! permanently deletes selected items by their opaque IDs. It replaces the
//! file list while shown, so no file command (rename, paste, new folder,
//! drop) can act on trash payloads. The trash has no watcher: anything that
//! changes it bumps `AppState::trash_revision`, and a pane showing the bin
//! lists it again.

use explorer_core::DirArena;
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{PaneEvent, PaneView, ToastKind, DETAILS_ROW, SELECTION_BAR};
use crate::domain::commands::CommandId;
use crate::domain::format::format_size;
use crate::domain::menu::{MenuEntry, MenuItem};
use crate::domain::navigation::NavKey;
use crate::domain::selection::{ClickModifiers, SelectionChange};
use crate::domain::status::KindCounts;
use crate::model::trash::{self, Column, Report, TrashEntry};
use crate::ui::app_state::AppState;
use crate::ui::menus::{Dispatch, FileMenu, MenuCommand, MenuStyle};
use crate::ui::theme::Tokens;

/// Bin row and toolbar actions (also its context menu).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub enum BinAction {
    Restore,
    DeletePermanently,
    /// The background menu's "Open in System File Manager".
    OpenSystemView,
}

/// The Recycle Bin's menu for `selected` (`ContextMenu.svelte` in the
/// Trash, which lists only the Trash's contributed actions,
/// `state/trash-location.ts`): Restore when every selected item has a
/// recorded origin, then Permanently Delete…; with no selection (a press
/// off the rows) only "Open in System File Manager" (`trash.open-system`).
pub fn bin_menu_entries(selected: &[TrashEntry]) -> Vec<MenuEntry<MenuCommand>> {
    if selected.is_empty() {
        return vec![MenuEntry::Item(
            MenuItem::new(
                "Open in System File Manager",
                MenuCommand::Dispatch(Dispatch::new(BinAction::OpenSystemView)),
            )
            .icon("menu-trash-open-system"),
        )];
    }
    let restorable = selected.iter().all(|e| e.original_path.is_some());
    let restore = restorable.then(|| {
        MenuEntry::Item(
            MenuItem::new(
                "Restore",
                MenuCommand::Dispatch(Dispatch::new(BinAction::Restore)),
            )
            .icon("menu-trash-restore"),
        )
    });
    restore
        .into_iter()
        .chain(std::iter::once(MenuEntry::Item(
            MenuItem::new(
                "Permanently Delete\u{2026}",
                MenuCommand::Dispatch(Dispatch::new(BinAction::DeletePermanently)),
            )
            .icon("menu-trash-delete"),
        )))
        .collect()
}

/// The bin's rows sit this far inside the list on each side.
pub(super) const ROW_INSET: f32 = 8.0;

const COLUMNS: [(Column, &str); 4] = [
    (Column::Name, "Name"),
    (Column::OriginalLocation, "Original location"),
    (Column::Deleted, "Date deleted"),
    (Column::Size, "Size"),
];

impl PaneView {
    /// Whether the pane shows the Recycle Bin.
    pub fn in_bin(&self) -> bool {
        trash::is_location(self.state.path())
    }

    /// The listed bin entries in display order (for tests and the status
    /// bar).
    pub fn bin_entries(&self) -> Vec<TrashEntry> {
        self.bin.rows().cloned().collect()
    }

    /// Status-bar counts while the bin is shown: (listed, selected).
    pub fn bin_counts(&self) -> (KindCounts, KindCounts) {
        (
            trash::counts(self.bin.rows()),
            trash::counts(self.bin.selected().iter()),
        )
    }

    /// Lists the trash for load `ticket`. The pane's own listing becomes an
    /// empty one for `trash://`, so history, tabs and Back work unchanged.
    pub(super) fn load_bin(&mut self, ticket: u64, path: String, cx: &mut Context<Self>) {
        self._watch = None;
        self.refresh_timer = None;
        let bin_ticket = self.bin.begin_load();
        self.bin_revision = AppState::get(cx).trash_revision;
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let listed = trash::list().await;
            this.update(cx, |this, cx| {
                let entered =
                    this.state.listing().map(|l| l.path_wire().to_string()) != Some(path.clone());
                if !this
                    .state
                    .apply_load(ticket, Ok(std::sync::Arc::new(DirArena::empty(path))))
                {
                    return;
                }
                this.follow_graph(None, cx);
                this.repo_root = None;
                let entries = match listed {
                    Ok(listing) => {
                        if let Some(message) = trash::issues_message(&listing.issues) {
                            cx.emit(PaneEvent::Toast(ToastKind::Error, message));
                        }
                        Ok(listing.entries)
                    }
                    Err(e) => Err(format!("Could not read the trash: {e}")),
                };
                if this.bin.apply(bin_ticket, entries) && entered {
                    this.bin.select_first();
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Lists the bin again when something changed the trash.
    pub(super) fn on_app_state(&mut self, cx: &mut Context<Self>) {
        if !self.loaded {
            return;
        }
        // Row thumbnails change every row's height (#1465): keep the
        // cursor on screen at the new pitch.
        // (The layout's row height as last rendered; `render` applies a
        // new layout's.)
        let metrics = AppState::get(cx)
            .settings
            .row_metrics_for(self.layout_row_height());
        // So does the Tiles size.
        let tiles = self.wanted_tile_layout(cx);
        if metrics != self.state.row_metrics || tiles != self.state.tile_layout {
            self.state.row_metrics = metrics;
            self.state.tile_layout = tiles;
            self.reveal_cursor();
            cx.notify();
        }
        // The Folder Peek setting applies live (#1238).
        let classic = !AppState::get(cx).settings.folder_peek;
        if self.wanted_capability(cx) != self.state.capability()
            || classic != self.peek.classic_columns.is_some()
        {
            self.sync_peek(cx);
            self.reveal_cursor();
            cx.notify();
        }
        if AppState::dir_change_seq(cx) != self.miller_changes_seen() {
            self.apply_dir_changes(cx);
        }
        // Settings (layers, hidden files, hide empty) change the columns.
        self.sync_miller(cx);
        let revision = AppState::get(cx).trash_revision;
        if revision != self.bin_revision {
            self.bin_revision = revision;
            if self.in_bin() {
                self.refresh(cx);
            }
        }
    }

    /// Commands while the bin is shown. Returns whether it handled `id`;
    /// navigation and view commands fall through to the file list.
    pub(super) fn run_in_bin(
        &mut self,
        id: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use CommandId::*;
        match id {
            SelectAll => {
                let order = self.bin.order().to_vec();
                self.bin.selection.select_all(order.as_slice());
            }
            ClearSelection => self.bin.selection.clear(),
            Delete | PermanentDelete => self.request_purge(window, cx),
            OpenSelected => {
                if let Some(entry) = self.bin.selected().into_iter().next() {
                    cx.emit(PaneEvent::Toast(
                        ToastKind::Info,
                        format!(
                            "Restore {} to open it. Right-click it and choose Restore.",
                            entry.name
                        ),
                    ));
                }
            }
            SortByName => self.bin.click_sort(Column::Name),
            SortByModified => self.bin.click_sort(Column::Deleted),
            SortBySize => self.bin.click_sort(Column::Size),
            // Nothing can be created in, pasted into or renamed in the trash.
            Rename | NewFolder | NewFile | Copy | Cut | Paste | CopyToOtherPane
            | MoveToOtherPane | GoUp | SortByType | SortByLength => {}
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Arrow keys move the bin's cursor (Shift extends).
    pub(super) fn bin_nav(&mut self, key: NavKey, shift: bool) -> bool {
        let order = self.bin.order().to_vec();
        if order.is_empty() {
            return false;
        }
        let at = self.bin.selection.cursor_index(order.as_slice());
        let last = order.len() - 1;
        let target = match (key, at) {
            (NavKey::Up, Some(i)) => i.saturating_sub(1),
            (NavKey::Down, Some(i)) => (i + 1).min(last),
            (NavKey::Up | NavKey::Down, None) | (NavKey::Home, _) => 0,
            (NavKey::End, _) => last,
            _ => return false,
        };
        let change = if shift {
            SelectionChange::Extend
        } else {
            SelectionChange::Replace
        };
        self.bin.selection.move_to(order.as_slice(), target, change);
        self.bin.keys_on_list = false;
        self.rows_scroll
            .scroll_to_item(target, ScrollStrategy::Nearest);
        true
    }

    /// Opens the Recycle Bin's menu for its selection at `at` (window
    /// coordinates), in the file menu's look: the background menu without
    /// a selection.
    pub(super) fn open_bin_menu(
        &mut self,
        at: Point<Pixels>,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = bin_menu_entries(&self.bin.selected());
        let target = self.focus.clone();
        let menu = cx.new(|cx| {
            FileMenu::styled(
                entries,
                MenuStyle::Context,
                target,
                from_keyboard,
                window,
                cx,
            )
        });
        self.show_menu(menu, at, window, cx);
    }

    pub(super) fn bin_action(
        &mut self,
        action: &BinAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            BinAction::Restore => self.restore_selected(window, cx),
            BinAction::DeletePermanently => self.request_purge(window, cx),
            BinAction::OpenSystemView => crate::ui::file_actions::open_recycle_bin(window, cx),
        }
    }

    /// Restores the selected items to their original folders. The platform
    /// refuses an occupied destination or a missing original folder per
    /// item, leaving that item in the trash.
    pub fn restore_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.bin.selected();
        if entries.is_empty() {
            return;
        }
        let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
        let client = crate::ui::mutations::session(window, cx).client;
        let work = bin_work(cx, move |m| m.restore_trash(client, ids));
        cx.spawn_in(window, async move |this, cx| {
            let forward = work.await;
            let result = forward.result;
            this.update(cx, |_, cx| {
                let report = match &result {
                    Ok(outcome) => trash::restore_report(outcome, &entries),
                    Err(e) => failed(format!("Could not restore from the trash: {e}")),
                };
                emit_report(report, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Asks before permanently deleting the selected items.
    pub fn request_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.bin.selected();
        if entries.is_empty() {
            return;
        }
        crate::ui::dialogs::confirm_purge(cx.entity().downgrade(), entries, window, cx);
    }

    /// Permanently deletes `entries` from the trash, by ID.
    pub fn purge(
        &mut self,
        entries: Vec<TrashEntry>,
        client: crate::model::mutations::ClientId,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
        let work = bin_work(cx, move |m| m.purge_trash(client, ids));
        cx.spawn(async move |this, cx| {
            let result = work.await.result;
            this.update(cx, |_, cx| {
                let report = match &result {
                    Ok(outcome) => trash::purge_report(outcome, &entries),
                    Err(e) => failed(format!("Delete failed: {e}")),
                };
                emit_report(report, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_bin(&mut self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        if !self.bin.is_loaded() {
            return placeholder("Loading...", tk);
        }
        if let Some(e) = self.bin.error() {
            return placeholder(e, tk);
        }
        let selected = self.bin.selected();
        let can_restore =
            !selected.is_empty() && selected.iter().all(|e| e.original_path.is_some());
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(8.))
            .px(tk.px(16.))
            .py(tk.px(8.))
            .child(
                div()
                    .flex_1()
                    .text_size(tk.text_px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tk.c(|t| t.text_primary))
                    .child("Recycle Bin"),
            )
            .child(bin_button(
                "bin-restore",
                "Restore",
                can_restore,
                BinAction::Restore,
                tk,
                cx,
            ))
            .child(bin_button(
                "bin-delete",
                "Delete Permanently…",
                !selected.is_empty(),
                BinAction::DeletePermanently,
                tk,
                cx,
            ));
        let body = if self.bin.is_empty() {
            placeholder("The Recycle Bin is empty", tk)
        } else {
            uniform_list(
                "bin-rows",
                self.bin.len(),
                cx.processor(|this, range, _, cx| this.render_bin_rows(range, cx)),
            )
            .track_scroll(&self.rows_scroll)
            .w_full()
            .flex_1()
            .pt(tk.px(4.))
            .into_any_element()
        };
        // A right press off the rows, under the header, clears the
        // selection and opens the Trash's background menu
        // (`handleBackgroundContextMenu`, KIT-B-R1): only "Open in System
        // File Manager". A row's own press stops before this.
        // The list's box: Shift+F10's anchor while the keyboard is on the
        // list rather than a row.
        let list_bounds = self.bin_list.clone();
        let body = div()
            .id("bin-body")
            .test_support()
            .on_prepaint(move |bounds, _, _| list_bounds.set(bounds))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    cx.emit(PaneEvent::Activated);
                    this.focus.focus(window, cx);
                    this.bin.selection.clear();
                    this.bin.keys_on_list = true;
                    this.open_bin_menu(e.position, false, window, cx);
                    cx.notify();
                }),
            )
            .child(body);
        div()
            .id("bin")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            // A right press on the toolbar or header clears the selection
            // and opens no menu. The file menu never opens here.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    cx.emit(PaneEvent::Activated);
                    this.focus.focus(window, cx);
                    this.bin.selection.clear();
                    cx.notify();
                }),
            )
            .child(toolbar)
            .child(self.render_bin_header(tk, cx))
            .child(body)
            .into_any_element()
    }

    fn render_bin_header(&self, tk: &Tokens, cx: &mut Context<Self>) -> impl IntoElement {
        let sort = self.bin.sort();
        div()
            .id("bin-header")
            .test_support()
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .py(tk.px(6.))
            // Row inset + row padding + selection bar, so header and row
            // cells share their left edges.
            .pl(tk.px(16.) + tk.px(SELECTION_BAR))
            .pr(tk.px(16.))
            .border_b_1()
            .border_color(tk.c(|t| t.divider.over(t.background)))
            .children(COLUMNS.iter().map(|&(column, label)| {
                let active = sort.is_some_and(|(c, _)| c == column);
                let text = label.to_uppercase();
                column_cell(column, tk)
                    .id(SharedString::from(format!("bin-col-{label}")))
                    .test_support()
                    .px(tk.px(8.))
                    .py(tk.px(4.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .text_size(tk.text_px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if active {
                        tk.c(|t| t.text_primary)
                    } else {
                        tk.c(|t| t.text_tertiary)
                    })
                    .hover(|s| s.bg(Tokens::get(cx).c(|t| t.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bin.click_sort(column);
                        cx.notify();
                    }))
                    .child(text.clone().test_text(text))
            }))
    }

    fn render_bin_rows(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tk = Tokens::get(cx);
        let order = self.bin.order().to_vec();
        range
            .filter_map(|ix| {
                let id = order.get(ix)?.clone();
                let entry = self.bin.entry(&id)?.clone();
                let selected = self.bin.selection.is_selected(&id);
                let location = trash::location_text(&entry);
                let deleted = entry
                    .deleted_at
                    .as_deref()
                    .map(deleted_text)
                    .unwrap_or_default();
                let size = if entry.kind == "directory" {
                    super::EMPTY_CELL.to_string()
                } else {
                    format_size(entry.size)
                };
                let cells = [entry.name.clone(), location, deleted, size];
                let hover = tk.c(|t| t.hover);
                // The cursor row's painted box anchors Shift+F10's menu
                // (KIT-B-R3), as for a file-list row: its inset holder's,
                // whose box has no border (`on_prepaint` measures inside
                // one, and the row has its 3px selection edge).
                let cursor_slot = (self.bin.selection.cursor() == Some(id.as_str()))
                    .then(|| self.cursor_row.clone());
                let row = div()
                    .id(SharedString::from(format!("bin-row-{id}")))
                    .test_support()
                    .w_full()
                    .h(tk.px(DETAILS_ROW))
                    .px(tk.px(8.))
                    .flex()
                    .items_center()
                    .border_l(tk.px(SELECTION_BAR))
                    .when(selected, |d| {
                        d.bg(tk.c(|t| t.selection()))
                            .border_color(tk.c(|t| t.accent))
                            .rounded_r(px(8.))
                    })
                    .when(!selected, |d| {
                        d.border_color(transparent_black())
                            .rounded(px(8.))
                            .hover(move |s| s.bg(hover))
                    })
                    .children(COLUMNS.iter().zip(cells).map(|(&(column, label), text)| {
                        column_cell(column, &tk)
                            .id(SharedString::from(format!("bin-cell-{label}-{id}")))
                            .test_support()
                            .px(tk.px(8.))
                            .text_size(tk.text_px(if column == Column::Name { 14. } else { 11. }))
                            .text_color(if column == Column::Name {
                                tk.c(|t| t.text_primary)
                            } else {
                                tk.c(|t| t.text_tertiary)
                            })
                            .child(text.clone().test_text(text))
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            cx.emit(PaneEvent::Activated);
                            this.focus.focus(window, cx);
                            this.bin.keys_on_list = false;
                            let order = this.bin.order().to_vec();
                            let mods = ClickModifiers {
                                toggle: e.modifiers.control || e.modifiers.platform,
                                range: e.modifiers.shift,
                            };
                            this.bin.selection.click(order.as_slice(), ix, mods);
                            if e.click_count == 2 {
                                this.run_in_bin(CommandId::OpenSelected, window, cx);
                            }
                            cx.notify();
                        }),
                    )
                    // A right press selects the row (unless it is already
                    // in the selection) and opens the bin's menu for the
                    // selection at the pointer; the pane's own handler
                    // (the file menu) never sees it.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            cx.emit(PaneEvent::Activated);
                            this.focus.focus(window, cx);
                            this.bin.keys_on_list = false;
                            let id = this.bin.order().get(ix).cloned();
                            if let Some(id) = id {
                                if !this.bin.selection.is_selected(&id) {
                                    this.bin.selection.select_only(id);
                                }
                            }
                            this.open_bin_menu(e.position, false, window, cx);
                            cx.notify();
                        }),
                    );
                // A drag carries the selection when it starts on a selected
                // row (else this row) and restores by ID where it lands.
                let dragged: Vec<TrashEntry> = if selected {
                    self.bin.selected()
                } else {
                    vec![entry.clone()]
                };
                // The WebView's bin rows are `FileItem`s: their ghost is the
                // row's icon over its name, like any Details row's.
                let metrics = self.state.row_metrics;
                let (count, ghost, picture) = (
                    dragged.len(),
                    dragged.first().map(|e| e.name.clone()).unwrap_or_default(),
                    dragged.first().map(|e| super::drag_ghost::GhostPicture {
                        name: e.name.clone(),
                        is_dir: e.kind == "directory",
                        is_git: false,
                        is_symlink: e.is_symlink,
                        box_size: metrics.icon_box,
                        glyph: metrics.icon_glyph,
                        thumb: None,
                        folder: None,
                    }),
                );
                let row = row.on_drag(TrashDrag(dragged), move |_, pointer, _, cx| {
                    let picture = picture.clone();
                    cx.new(|_| super::drag_ghost::DragGhost::new(count, &ghost, picture, pointer))
                });
                // The inset sits outside the row, so the row (and its
                // selection) spans the list as a Details row does.
                Some(
                    div()
                        .w_full()
                        .px(tk.px(ROW_INSET))
                        .child(row)
                        .when_some(cursor_slot, |d, slot| {
                            d.on_prepaint(move |bounds, _, _| slot.set(Some(bounds)))
                        })
                        .into_any_element(),
                )
            })
            .collect()
    }
}

fn failed(message: String) -> Report {
    Report {
        success: None,
        error: Some(message),
        trash_unavailable: Vec::new(),
    }
}

fn emit_report(report: Report, cx: &mut Context<PaneView>) {
    if let Some(message) = report.success {
        cx.emit(PaneEvent::Toast(ToastKind::Success, message));
    }
    if let Some(message) = report.error {
        cx.emit(PaneEvent::Toast(ToastKind::Error, message));
    }
}

/// Each column's share of the row: Name and Original location flex, the
/// date and size are fixed, as in Details.
fn column_cell(column: Column, tk: &Tokens) -> Div {
    let cell = div()
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis();
    match column {
        Column::Name => cell.flex_1().min_w_0(),
        Column::OriginalLocation => cell.flex_1().min_w_0(),
        Column::Deleted => cell.w(tk.px(150.)).flex_none(),
        Column::Size => cell.w(tk.px(90.)).flex_none().justify_end(),
    }
}

/// "2026-12-06 14:03" from the RFC 3339 deletion time.
fn deleted_text(at: &str) -> String {
    let local = at.replacen('T', " ", 1);
    local.chars().take(16).collect()
}

fn bin_button(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    action: BinAction,
    tk: &Tokens,
    cx: &mut Context<PaneView>,
) -> impl IntoElement {
    let hover = tk.c(|t| t.hover);
    div()
        .id(id)
        .test_support()
        .px(tk.px(10.))
        .py(tk.px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(tk.c(|t| t.divider.over(t.background)))
        .text_size(tk.text_px(12.))
        .text_color(if enabled {
            tk.c(|t| t.text_primary)
        } else {
            tk.c(|t| t.text_tertiary)
        })
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |s| s.bg(hover)).on_click(
                cx.listener(move |this, _, window, cx| this.bin_action(&action, window, cx)),
            )
        })
        .child(label)
}

fn placeholder(text: &str, tk: &Tokens) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(tk.text_px(13.))
        .text_color(tk.c(|t| t.text_secondary))
        .child(text.to_string().test_text(text.to_string()))
        .into_any_element()
}

/// Runs one Recycle Bin mutation in its turn (`ui::mutations::in_turn`),
/// then refreshes what it changed.
fn bin_work<T: Send + 'static, F>(
    cx: &App,
    start: impl FnOnce(&std::sync::Arc<crate::model::mutations::Mutations>) -> F,
) -> impl std::future::Future<Output = crate::model::mutations::Forward<T>>
where
    F: std::future::Future<Output = crate::model::mutations::Forward<T>>,
{
    let work = start(&AppState::get(cx).mutations);
    let app = cx.to_async();
    // App-level, so the listings and every bin view refresh even if this
    // pane or its window closed meanwhile.
    crate::ui::mutations::in_turn(
        async move {
            let forward = work.await;
            app.update(|cx| {
                crate::ui::mutations::publish(forward.affected.clone(), cx);
                AppState::trash_changed(cx);
            });
            forward
        },
        cx,
    )
}

/// Recycle Bin rows being dragged. A drop on a folder restores them into it
/// by their listed IDs (#1554, L:1554): never a move by path, so the
/// platform verifies each artifact and refuses an occupied name.
#[derive(Clone)]
pub struct TrashDrag(pub Vec<TrashEntry>);

impl PaneView {
    /// Restores dragged bin entries into `destination` (a wire folder).
    pub(crate) fn restore_dropped(
        &mut self,
        drag: &TrashDrag,
        destination: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = drag.0.clone();
        if entries.is_empty() || trash::is_location(&destination) {
            return;
        }
        let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
        let client = crate::ui::mutations::session(window, cx).client;
        let dest = destination.clone();
        let work = bin_work(cx, move |m| m.restore_trash_to(client, ids, dest));
        cx.spawn_in(window, async move |this, cx| {
            let forward = work.await;
            this.update(cx, |_, cx| {
                let report = match &forward.result {
                    Ok(outcome) => trash::restore_to_report(outcome, &entries, &destination),
                    Err(e) => failed(format!("Could not restore from the trash: {e}")),
                };
                emit_report(report, cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{bin_menu_entries, BinAction};
    use crate::domain::menu::MenuEntry;
    use crate::model::trash::TrashEntry;
    use crate::ui::menus::{Dispatch, MenuCommand};

    fn entry(name: &str, original: Option<&str>) -> TrashEntry {
        TrashEntry {
            id: name.into(),
            name: name.into(),
            original_path: original.map(Into::into),
            deleted_at: None,
            kind: "file",
            size: 0,
            is_symlink: false,
        }
    }

    fn items(selected: &[TrashEntry]) -> Vec<(String, MenuCommand)> {
        bin_menu_entries(selected)
            .into_iter()
            .map(|e| match e {
                MenuEntry::Item(i) => (i.label, i.command),
                other => panic!("only items: {other:?}"),
            })
            .collect()
    }

    /// `ContextMenu.svelte`'s trash scope: Restore only when every selected
    /// entry knows where it came from, Permanently Delete always, and
    /// without a selection only "Open in System File Manager"
    /// (`trash.open-system`, `when: entries.length === 0`).
    #[test]
    fn restore_needs_every_selected_entrys_origin() {
        let restore = MenuCommand::Dispatch(Dispatch::new(BinAction::Restore));
        let delete = MenuCommand::Dispatch(Dispatch::new(BinAction::DeletePermanently));
        assert_eq!(
            items(&[]),
            [(
                "Open in System File Manager".to_string(),
                MenuCommand::Dispatch(Dispatch::new(BinAction::OpenSystemView))
            )]
        );
        assert_eq!(
            items(&[entry("a", Some("/home/u/a")), entry("b", Some("/home/u/b"))]),
            [
                ("Restore".to_string(), restore.clone()),
                ("Permanently Delete\u{2026}".to_string(), delete.clone()),
            ]
        );
        assert_eq!(
            items(&[entry("a", Some("/home/u/a")), entry("b", None)]),
            [("Permanently Delete\u{2026}".to_string(), delete)]
        );
        assert_ne!(
            restore,
            MenuCommand::Dispatch(Dispatch::new(BinAction::DeletePermanently))
        );
    }
}
