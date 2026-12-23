//! The Recycle Bin location (`trash://`, L:863), drawn by the file list in
//! the pane's view mode like any folder (`state/trash-location.ts`: panes
//! "navigate, sort, select and switch views through the ordinary explorer
//! path; only listing and restore are special"). The platform lists the
//! real trash (`model::trash`); each item is a row named by its opaque ID
//! (`trash://<id>`) and shown by its own name, its Type column the folder
//! it came from and its date its deletion (`DetailsView.svelte`). Restore
//! and permanent delete act on the selected rows' IDs; no file command
//! (rename, paste, new folder, a drop) acts in it. The trash has no
//! watcher: anything that changes it bumps `AppState::trash_revision`, and
//! a pane showing the bin lists it again.

use std::cell::OnceCell;
use std::sync::Arc;

use gpui_kit::*;

use super::{PaneEvent, PaneView, ToastKind};
use crate::domain::commands::CommandId;
use crate::model::pane::LoadError;
use crate::model::trash::{self, Report, TrashEntry};
use crate::ui::app_state::AppState;

/// The Recycle Bin's menu actions (`trash.restore`, `trash.delete`,
/// `trash.open-system`).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub enum BinAction {
    Restore,
    DeletePermanently,
    /// The background menu's "Open in System File Manager".
    OpenSystemView,
    /// The background menu's "Empty Trash…" (`trash.empty`, #2234).
    EmptyTrash,
}

impl PaneView {
    /// Whether the pane lists the Recycle Bin: what is listed, not where
    /// the history points, so the bin's rows stay bin rows until the next
    /// folder lands.
    pub fn in_bin(&self) -> bool {
        self.state
            .listing()
            .is_some_and(|l| trash::is_location(l.path_wire()))
    }

    /// The trashed item a bin row's path names.
    pub(super) fn bin_entry(&self, path: &str) -> Option<&TrashEntry> {
        self.bin.get(trash::entry_id(path)?)
    }

    /// The listed bin entries in display order (for tests).
    pub fn bin_entries(&self) -> Vec<TrashEntry> {
        (0..self.state.len())
            .filter_map(|i| self.bin_entry(&self.state.path_at(i)).cloned())
            .collect()
    }

    /// The selected bin entries in display order.
    pub(crate) fn bin_selected(&self) -> Vec<TrashEntry> {
        self.state
            .selection
            .ordered(&self.state.rows())
            .iter()
            .filter_map(|p| self.bin_entry(p).cloned())
            .collect()
    }

    /// What a drag of the row for `path` carries: the selected items when
    /// the row is among them, else its own.
    pub(super) fn bin_dragged(&self, path: &str) -> Vec<TrashEntry> {
        if self.state.selection.is_selected(path) {
            self.bin_selected()
        } else {
            self.bin_entry(path).cloned().into_iter().collect()
        }
    }

    /// Lists the trash for load `ticket` (`listTrashLocation`): the rows
    /// land as the pane's listing, shown by the items' names.
    pub(super) fn load_bin(&mut self, ticket: u64, cx: &mut Context<Self>) {
        self.watch = None;
        self.refresh_timer = None;
        self.bin_revision = AppState::get(cx).trash_revision;
        let listed = (AppState::get(cx).trash_lister)();
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let listed = listed.await;
            this.update(cx, |this, cx| {
                let shown = this.in_bin();
                let (read, before) = (
                    listed.is_ok(),
                    this.state.listing().map(|l| l.arena().clone()),
                );
                let landed = match listed {
                    Ok(listing) => {
                        let issues = trash::issues_message(&listing.issues);
                        let bin = trash::bin_listing(listing.entries);
                        let labels = bin
                            .entries
                            .iter()
                            .map(|(id, e)| (id.clone(), e.name.clone()))
                            .collect();
                        let landed = this.state.apply_labeled_load(
                            ticket,
                            Arc::new(bin.arena),
                            Arc::new(labels),
                        );
                        if landed {
                            this.bin = Arc::new(bin.entries);
                            if let Some(message) = issues {
                                cx.emit(PaneEvent::Toast(ToastKind::Error, message));
                            }
                        }
                        landed
                    }
                    Err(e) => this.state.apply_load(
                        ticket,
                        Err(LoadError::Other(
                            crate::domain::trash_label::platform_trash_text(&format!(
                                "Could not read the Trash: {e}"
                            )),
                        )),
                    ),
                };
                if !landed {
                    return;
                }
                this.loading_reveal = (None, false);
                this.follow_graph(None, cx);
                this.repo_scope = None;
                this.read_git_ahead(cx);
                if let Some((_, landing)) = this.on_landing.take_if(|(t, _)| *t == ticket) {
                    let after = this.state.listing().map(|l| l.arena().clone());
                    this.say_landed(landing, read, before == after, cx);
                }
                this.sync_peek(cx);
                if !shown {
                    this.rows_scroll.scroll_to_item(0, ScrollStrategy::Top);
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
        self.follow_plugins(cx);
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
        let revision = AppState::get(cx).provenance_revision;
        if revision != self.provenance_seen {
            self.provenance_seen = revision;
            if self.lineage_task.is_some() {
                let dir = self.state.path().to_string();
                self.refresh_lineage(&dir, cx);
            }
        }
        let revision = AppState::get(cx).trash_revision;
        if revision != self.bin_revision {
            self.bin_revision = revision;
            if self.in_bin() {
                self.refresh(cx);
            }
        }
    }

    /// Commands while the bin is shown. Returns whether it handled `id`;
    /// navigation, selection, sorting and view commands fall through to the
    /// file list.
    pub(super) fn run_in_bin(
        &mut self,
        id: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use CommandId::*;
        match id {
            Delete | PermanentDelete => self.request_purge(window, cx),
            OpenSelected => self.explain_trashed_open(cx),
            // Nothing can be created in, pasted into or renamed in the trash.
            Rename | NewFolder | NewFile | Copy | Cut | Paste | PasteAsTextFile | PasteImage
            | CopyToOtherPane | MoveToOtherPane | GoUp | SortByType | SortByLength => {}
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Opening a trashed item explains how to get it back
    /// (`explainTrashedOpen`).
    pub(super) fn explain_trashed_open(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self.bin_selected().into_iter().next() {
            cx.emit(PaneEvent::Toast(
                ToastKind::Info,
                format!(
                    "Restore {} to open it. Right-click it and choose Restore.",
                    entry.name
                ),
            ));
        }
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
            BinAction::EmptyTrash => self.empty_trash(window, cx),
        }
    }

    /// Restores the selected items to their original folders. The platform
    /// refuses an occupied destination or a missing original folder per
    /// item, leaving that item in the trash.
    pub fn restore_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.bin_selected();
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
        let entries = self.bin_selected();
        if entries.is_empty() {
            return;
        }
        crate::ui::dialogs::confirm_purge(cx.entity().downgrade(), entries, window, cx);
    }

    /// Lists the Trash as it is now, then asks before permanently deleting
    /// all of it, as for a selection; says so when it is already empty
    /// (`emptyTrash`, #2234). Works from any folder.
    pub fn empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = (AppState::get(cx).trash_lister)();
        let pane = cx.entity().downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let listed = listed.await;
            this.update_in(cx, |_, window, cx| match listed {
                Ok(listing) if listing.entries.is_empty() => cx.emit(PaneEvent::Toast(
                    ToastKind::Info,
                    crate::domain::trash_label::platform_trash_text("The Trash is already empty"),
                )),
                Ok(listing) => crate::ui::dialogs::confirm_purge(pane, listing.entries, window, cx),
                Err(e) => emit_report(
                    failed(crate::domain::trash_label::platform_trash_text(&format!(
                        "Could not read the Trash: {e}"
                    ))),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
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
}

pub(super) fn failed(message: String) -> Report {
    Report {
        success: None,
        notice: None,
        error: Some(message),
        trash_unavailable: Vec::new(),
    }
}

pub(super) fn emit_report(report: Report, cx: &mut Context<PaneView>) {
    if let Some(message) = report.success {
        cx.emit(PaneEvent::Toast(ToastKind::Success, message));
    }
    if let Some(message) = report.notice {
        cx.emit(PaneEvent::Toast(ToastKind::Info, message));
    }
    if let Some(message) = report.error {
        cx.emit(PaneEvent::Toast(ToastKind::Error, message));
    }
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
/// Filled when the drag starts, as [`super::EntryDrag`]'s paths are.
#[derive(Clone, Default)]
pub struct TrashDrag(OnceCell<Vec<TrashEntry>>);

impl TrashDrag {
    pub(super) fn begin(&self, entries: Vec<TrashEntry>) {
        self.0.get_or_init(|| entries);
    }

    pub(super) fn entries(&self) -> &[TrashEntry] {
        self.0.get().map_or(&[], Vec::as_slice)
    }
}

impl PaneView {
    /// Restores dragged bin entries into `destination` (a wire folder).
    pub(crate) fn restore_dropped(
        &mut self,
        drag: &TrashDrag,
        destination: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = drag.entries().to_vec();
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
