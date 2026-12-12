//! Miller columns: the ancestor folders of the browsed one, as columns left
//! of the file list (`MillerColumns.svelte`, #229). The layer count is the
//! pane's own choice or the Settings count ([`miller::effective_layers`]);
//! the listings and their freshness live in [`MillerListings`].

use std::collections::HashMap;

use crate::ui::tooltip::TooltipExt as _;
use explorer_core::{OsVfs, ScanMode, ScanOptions, Vfs};
use explorer_platform::files::emptiness::directory_is_empty;
use futures::StreamExt as _;
use gpui_kit::base::{HandleEdge, TestTextExt as _};
use gpui_kit::component::resize_handle;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{EmptyDrag, EntryDrag, PaneEvent, PaneView};
use crate::domain::button_keys::{ButtonKeys, KeyOutcome};
use crate::domain::commands::CommandId;
use crate::domain::miller::{self, ColumnEntry, ColumnSpec};
use crate::domain::wire::native;
use crate::model::miller::{Load, MillerListings, Probe};
use crate::ui::app_state::AppState;
use crate::ui::icons::entry_icon;
use crate::ui::theme::Tokens;
use crate::ui::watch_slot::WatchSlot;

/// Debounce for a watched column's re-read (the WebView's 150 ms).
const REFRESH_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

/// Payload while dragging the panel's right edge.
#[derive(Clone)]
pub struct MillerResize;

#[derive(Default)]
pub(super) struct PaneMiller {
    pub listings: MillerListings,
    watches: HashMap<String, WatchSlot>,
    refreshes: HashMap<String, Task<()>>,
    /// The last [`AppState::dir_changes`] entry this pane applied.
    changes_seen: u64,
    /// The panel width while its edge is dragged (saved on release).
    draft: Option<f32>,
    /// Each shown entry's focus, a Tab stop as the WebView's `<button
    /// class="col-entry">` is.
    focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    /// Enter and Space on a focused entry, as on a `<button>`.
    keys: ButtonKeys<String>,
}

impl PaneMiller {
    pub fn new(changes_seen: u64) -> Self {
        Self {
            changes_seen,
            ..Self::default()
        }
    }

    /// `path`'s entry focus, made on first use.
    fn entry_focus(&self, path: &str, cx: &mut App) -> FocusHandle {
        self.focus
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// The entries' focus handles (the pane's focus regions).
    pub(super) fn focus_handles(&self) -> Vec<FocusHandle> {
        self.focus.borrow().values().cloned().collect()
    }
}

/// A column as drawn: its spec and the folders it shows.
struct Column {
    spec: ColumnSpec,
    entries: Option<Vec<ColumnEntry>>,
}

/// Lists `path`'s folders (names only: no stat beyond symlinks).
fn read_folders(path: &str) -> Result<Vec<ColumnEntry>, String> {
    let options = ScanOptions {
        mode: ScanMode::LazyName,
        probe_git_repos: false,
        ..ScanOptions::default()
    };
    let (arena, _) = OsVfs.scan_dir(path, &options).map_err(|e| e.to_string())?;
    Ok((0..arena.len() as u32)
        .filter_map(|i| arena.row(i))
        .filter(|r| r.is_dir())
        .map(|r| ColumnEntry {
            name: r.name_wire().into_owned(),
            path: r.path_wire(),
        })
        .collect())
}

impl PaneView {
    /// The layer count this pane shows.
    pub fn miller_layers(&self, cx: &App) -> u8 {
        miller::effective_layers(self.state.miller, AppState::get(cx).settings.miller_layers)
    }

    /// Whether a shown Miller column lists `path` (`MillerColumns.svelte`'s
    /// drag `isListed`).
    pub(super) fn miller_lists(&self, path: &str) -> bool {
        let listings = &self.miller.listings;
        listings.shown().iter().any(|column| {
            listings
                .entries(column)
                .is_some_and(|entries| entries.iter().any(|e| e.path == path))
        })
    }

    /// `view.millerLayers0..3` and `view.toggleMillerColumns` on this pane.
    pub(super) fn run_miller(&mut self, id: CommandId, cx: &mut Context<Self>) {
        let settings = &AppState::get(cx).settings;
        self.state.miller = Some(match id {
            CommandId::MillerLayers0 => 0,
            CommandId::MillerLayers1 => 1,
            CommandId::MillerLayers2 => 2,
            CommandId::MillerLayers3 => 3,
            _ => miller::toggled(
                self.state.miller,
                settings.miller_layers,
                settings.miller_layers_preferred,
            ),
        });
        self.sync_miller(cx);
    }

    /// The columns to show: none while the commit graph replaces the list.
    fn miller_specs(&self, cx: &App) -> Vec<ColumnSpec> {
        if self.graph().is_some() {
            return Vec::new();
        }
        miller::columns(self.state.path(), self.miller_layers(cx))
    }

    /// Brings the listings, watches and emptiness answers in line with the
    /// columns the pane should show. Cheap when nothing changed.
    pub(super) fn sync_miller(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<String> = self.miller_specs(cx).into_iter().map(|c| c.path).collect();
        if paths.as_slice() != self.miller.listings.shown() {
            let loads = self.miller.listings.show(&paths);
            for load in loads {
                self.spawn_miller_load(load, cx);
            }
            self.update_miller_watches(cx);
        }
        self.probe_miller(cx);
    }

    fn spawn_miller_load(&mut self, load: Load, cx: &mut Context<Self>) {
        let path = load.path.clone();
        let latency = AppState::get(cx).listing_latency;
        let executor = cx.background_executor().clone();
        let disk = AppState::spawn_blocking(cx, move || read_folders(&path));
        cx.spawn(async move |this, cx| {
            let result = disk.await;
            if !latency.is_zero() {
                executor.timer(latency).await;
            }
            this.update(cx, |this, cx| {
                if this.miller.listings.apply(&load, result) {
                    this.probe_miller(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks which folders of each shown column are empty under the current
    /// hidden-file setting: "hide empty" leaves them out, and otherwise
    /// they are ghosted like an empty folder in the file list.
    fn probe_miller(&mut self, cx: &mut Context<Self>) {
        let show_hidden = self.state.show_hidden();
        let columns = self.miller.listings.shown().to_vec();
        for column in columns {
            if let Some(probe) = self.miller.listings.probe(&column, show_hidden) {
                self.spawn_miller_probe(probe, cx);
            }
        }
    }

    fn spawn_miller_probe(&mut self, probe: Probe, cx: &mut Context<Self>) {
        let (paths, hidden) = (probe.paths.clone(), probe.show_hidden);
        let disk = AppState::spawn_blocking(cx, move || {
            paths
                .into_iter()
                .map(|p| {
                    let empty = directory_is_empty(&native(&p), hidden);
                    (p, empty)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let answers = disk.await;
            this.update(cx, |this, cx| {
                if this.miller.listings.apply_probe(&probe, answers) {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Watches exactly the shown columns (A:056).
    fn update_miller_watches(&mut self, cx: &mut Context<Self>) {
        let wanted = self.miller.listings.shown().to_vec();
        // A refused watch is asked for again; a hidden column's watch, or
        // its registration still running, is dropped (PV-a2-W1).
        self.miller
            .watches
            .retain(|p, slot| wanted.contains(p) && !slot.refused());
        self.miller.refreshes.retain(|p, _| wanted.contains(p));
        let watcher = AppState::get(cx).watcher.clone();
        for path in wanted {
            if self.miller.watches.contains_key(&path) {
                continue;
            }
            let watched = path.clone();
            let registration =
                AppState::spawn_registration(cx, watcher.registration(&native(&path)));
            let slot = WatchSlot::new(registration, |reg| {
                cx.spawn(async move |this, cx| {
                    // Landed: the column is read again, for a change made
                    // after its first read (`watch_slot::landed`).
                    let Some((_guard, mut rx, Ok(()))) = reg
                        .watch(|| this.update(cx, |this, cx| this.miller_watch_event(&watched, cx)))
                        .await
                    else {
                        return;
                    };
                    while rx.next().await.is_some() {
                        while rx.try_recv().is_ok() {}
                        if this
                            .update(cx, |this, cx| this.miller_watch_event(&watched, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
            });
            self.miller.watches.insert(path, slot);
        }
    }

    /// A watched column changed on disk: re-read it shortly.
    fn miller_watch_event(&mut self, path: &str, cx: &mut Context<Self>) {
        self.miller.listings.mark_dirty(path);
        if self.miller.refreshes.contains_key(path) {
            return;
        }
        let timer = cx.background_executor().timer(REFRESH_DELAY);
        let owned = path.to_string();
        let task = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                this.miller.refreshes.remove(&owned);
                this.miller_changed(&owned, cx);
            })
            .ok();
        });
        self.miller.refreshes.insert(path.to_string(), task);
    }

    fn miller_changed(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(load) = self.miller.listings.changed(path) {
            self.spawn_miller_load(load, cx);
        }
        self.probe_miller(cx);
        cx.notify();
    }

    /// Applies the folders this process changed since the pane last looked
    /// (#598): a shown column re-reads at once, without a watcher.
    pub(super) fn apply_dir_changes(&mut self, cx: &mut Context<Self>) {
        let seen = self.miller.changes_seen;
        let fresh: Vec<String> = AppState::get(cx)
            .dir_changes
            .iter()
            .filter(|(seq, _)| *seq > seen)
            .map(|(_, dir)| dir.clone())
            .collect();
        if fresh.is_empty() {
            return;
        }
        self.miller.changes_seen = AppState::dir_change_seq(cx);
        // The listed folder itself: another pane's transfer, an Undo or a
        // recovery effect changed it (`af008e067`).
        let here = self.state.path().to_string();
        if fresh.contains(&here) {
            self.refresh(cx);
        }
        // Open Folder Peeks below it rescan the same way.
        for dir in fresh
            .iter()
            .filter(|d| *d != &here && crate::domain::paths::is_within(d, &here))
        {
            self.peek_changed(dir, cx);
        }
        for dir in fresh {
            self.miller_changed(&dir, cx);
        }
    }

    /// The panel's width in design pixels: a drag in progress, else the
    /// saved preference.
    fn miller_width(&self, cx: &App) -> f32 {
        self.miller
            .draft
            .unwrap_or(AppState::get(cx).settings.miller_width)
    }

    fn commit_miller_width(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(width) = self.miller.draft.take() {
            AppState::update_settings(cx, |s| s.miller_width = miller::clamp_width(width));
            cx.notify();
        }
    }

    /// The panel, or `None` when the pane shows no columns.
    pub(super) fn render_miller(
        &mut self,
        tk: &Tokens,
        lt: &crate::domain::layout::LayoutTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_miller(cx);
        let specs = self.miller_specs(cx);
        if specs.is_empty() {
            return None;
        }
        let state = AppState::get(cx);
        let settings = &state.settings;
        let (show_hidden, hide_empty) = (self.state.show_hidden(), settings.miller_hide_empty);
        let (manual, show_manual) = (&state.manual_hidden, settings.show_manually_hidden);
        let listings = &self.miller.listings;
        let columns: Vec<Column> = specs
            .into_iter()
            .map(|spec| {
                let entries = listings.entries(&spec.path).map(|all| {
                    miller::visible(
                        all,
                        show_hidden,
                        |name| !show_manual && manual.is_hidden(&spec.path, name),
                        hide_empty,
                        |p| listings.is_empty(p, show_hidden),
                        &spec.active_child,
                    )
                    .into_iter()
                    .cloned()
                    .collect()
                });
                Column { spec, entries }
            })
            .collect();
        {
            let shown: std::collections::HashSet<&str> = columns
                .iter()
                .flat_map(|c| c.entries.iter().flatten())
                .map(|e| e.path.as_str())
                .collect();
            self.miller
                .focus
                .borrow_mut()
                .retain(|p, _| shown.contains(p.as_str()));
        }
        let count = columns.len();
        let scale = tk.scale;
        let id = self.id;
        Some(
            div()
                .id(SharedString::from(format!("miller-{id}")))
                .test_support()
                .flex()
                .flex_shrink(1.)
                .w(tk.px(self.miller_width(cx)))
                .min_w(tk.px(miller::WIDTH_MIN))
                .h_full()
                .relative()
                .overflow_hidden()
                // `[data-region="miller"]`'s fill (`--miller-bg`); a
                // transparent one shows the pane or island under it.
                .when(lt.miller_fill.3 > 0, |d| {
                    d.bg(tk.c(|t| lt.miller_fill.over(t.card.over(t.background))))
                })
                // Inline, a hairline parts the columns from the list; in
                // its own island the gap does (and a line would paint into
                // the island's rounded corners).
                .when(!self.miller_hoisted, |d| {
                    d.border_r_1().border_color(tk.c(|t| t.divider))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, w, cx| {
                        this.focus.focus(w, cx);
                        cx.emit(PaneEvent::Activated);
                    }),
                )
                .children(
                    columns
                        .into_iter()
                        .enumerate()
                        .map(|(i, c)| self.render_miller_column(i, i + 1 == count, c, tk, cx)),
                )
                .child(
                    resize_handle::<MillerResize, EmptyDrag>(
                        SharedString::from(format!("miller-resize-{id}")),
                        Axis::Horizontal,
                    )
                    .inside(HandleEdge::Trailing)
                    .on_drag(MillerResize, |_, _, _, cx| cx.new(|_| EmptyDrag)),
                )
                .on_drag_move::<MillerResize>(cx.listener(
                    move |this, e: &DragMoveEvent<MillerResize>, _, cx| {
                        let width = f32::from(e.event.position.x - e.bounds.left()) / scale;
                        this.miller.draft = Some(miller::clamp_width(width));
                        cx.notify();
                    },
                ))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::commit_miller_width))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::commit_miller_width))
                .into_any_element(),
        )
    }

    fn render_miller_column(
        &self,
        i: usize,
        last: bool,
        column: Column,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Column { spec, entries } = column;
        let id = self.id;
        let full_path = spec.path.clone();
        let header = div()
            .id(SharedString::from(format!("miller-header-{id}-{i}")))
            .test_support()
            // `title={column.path}`.
            .gtk_tooltip(full_path.clone())
            .flex_none()
            .px(tk.px(8.))
            .py(tk.px(6.))
            .text_size(tk.text_px(10.))
            // `.col-header { letter-spacing: var(--letter-spacing-wide) }`
            // at `--font-size-caption` (11px; see `MILLER-T1`).
            .letter_spacing(tk.tracking(crate::ui::theme::WIDE_TRACKING_EM, 11.))
            // CSS `line-height: normal` (about 1.2), not GPUI's default.
            .line_height(relative(1.2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.c(|t| t.text_tertiary))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child({
                let name = spec.name.to_uppercase();
                name.clone().test_text(name)
            });
        let body = match entries {
            None => div()
                .p(tk.px(8.))
                .flex()
                .justify_center()
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .child("...")
                .into_any_element(),
            Some(entries) => div()
                .id(SharedString::from(format!("miller-entries-{id}-{i}")))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(tk.px(4.))
                .pb(tk.px(4.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .children(
                    entries
                        .into_iter()
                        .map(|e| self.render_miller_entry(e, &spec.active_child, tk, cx)),
                )
                .into_any_element(),
        };
        let column = div()
            .id(SharedString::from(format!("miller-col-{id}-{i}")))
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .when(!last, |d| d.border_r_1().border_color(tk.c(|t| t.divider)))
            .child(header)
            .child(body);
        // A drop on a column's background goes into that column's folder
        // (A:024, `miller-background`).
        self.drop_into(column, spec.path, cx).into_any_element()
    }

    fn render_miller_entry(
        &self,
        entry: ColumnEntry,
        active_child: &str,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = entry.path == active_child;
        // Ghosted as in the file list: hidden, known empty, or cut.
        let look = super::Ghost::of(
            miller::is_hidden(&entry.name),
            self.miller
                .listings
                .is_empty(&entry.path, self.state.show_hidden())
                == Some(true),
            AppState::get(cx).clipboard.is_cut(&entry.path),
        );
        let hover = tk.c(|t| t.hover);
        let ghost = entry.name.clone();
        // `.col-icon`: the folder glyph, 16px (drawn below as the column
        // draws it).
        let picture = super::drag_ghost::GhostPicture {
            name: entry.name.clone(),
            is_dir: true,
            is_git: false,
            is_symlink: false,
            box_size: 16.,
            glyph: 16.,
            thumb: None,
        };
        let target = entry.path.clone();
        let focus = self.miller.entry_focus(&entry.path, cx);
        // `:focus-visible`'s 2px focus-stroke outline, 2px inset.
        let ring = self.miller_ring.as_deref() == Some(entry.path.as_str());
        let row = div()
            .id(SharedString::from(format!("miller-entry-{}", entry.path)))
            .test_support()
            .track_focus(&focus)
            .key_context(crate::ui::actions::CONTROL)
            .relative()
            .children(ring.then(|| {
                div()
                    .id("miller-focus-ring")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .rounded(tk.px(8.))
                    .border(tk.px(2.))
                    .border_color(tk.c(|t| t.focus_stroke))
            }))
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(8.))
            .w_full()
            .px(tk.px(8.))
            .py(tk.px(4.))
            .border_1()
            .border_color(transparent_black())
            .rounded(tk.px(8.))
            .text_size(tk.text_px(13.))
            // `.col-entry` is a `<button>`.
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .line_height(relative(1.2))
            .text_color(tk.c(|t| t.text_primary))
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.bg(tk.c(|t| t.accent.mix_transparent(14.0)))
                        .font_weight(FontWeight::MEDIUM)
                } else {
                    d.hover(move |s| s.bg(hover))
                }
            })
            .child(
                super::ghost_icon(&entry.path, look, active)
                    .test_support()
                    .flex_none()
                    .size(tk.px(16.))
                    .flex()
                    .items_center()
                    .child(entry_icon(tk, &entry.name, true, false, false, 16.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(look.quiet_name, |d| {
                        d.text_color(tk.c(|t| t.text_secondary))
                    })
                    .child(entry.name.clone().test_text(entry.name.clone())),
            )
            // `.col-chevron`: the WebView's thin 7px chevron, tertiary at
            // half strength, the accent at full on the path.
            .child(
                div()
                    .id(SharedString::from(format!("miller-chevron-{}", entry.path)))
                    .test_support()
                    .flex_none()
                    .opacity(if active { 1.0 } else { 0.5 })
                    .child(crate::ui::icons::artwork_image(
                        crate::ui::icons::glyph(
                            "miller-chevron",
                            if active {
                                tk.t.accent
                            } else {
                                tk.t.text_tertiary
                            },
                        ),
                        f32::from(tk.px(7.)),
                    )),
            )
            // GPUI also clicks a focused element on Enter or Space; those
            // come through `ButtonKeys`, as a `<button>`'s do.
            .on_click(cx.listener({
                let target = target.clone();
                move |this, e: &ClickEvent, _, cx| {
                    if crate::ui::pointer_click(e) {
                        this.navigate(&target, cx);
                    }
                }
            }))
            .on_key_down(cx.listener({
                let target = target.clone();
                move |this, e: &KeyDownEvent, _, cx| {
                    let k = &e.keystroke;
                    let (keys, outcome) = std::mem::take(&mut this.miller.keys).key_down(
                        target.clone(),
                        &k.key,
                        k.modifiers.modified(),
                        e.is_held,
                    );
                    this.miller.keys = keys;
                    this.miller_key(outcome, &target, cx);
                }
            }))
            .on_key_up(cx.listener({
                let target = target.clone();
                move |this, e: &KeyUpEvent, _, cx| {
                    let (keys, outcome) = std::mem::take(&mut this.miller.keys)
                        .key_up(target.clone(), &e.keystroke.key);
                    this.miller.keys = keys;
                    this.miller_key(outcome, &target, cx);
                }
            }))
            // A press leaves the keyboard on the list (the panel focuses
            // it), as the entries' clicks navigate.
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            // `handleContextMenu`: the folder alone is selected (unless it
            // already is) and the pane's file menu opens on it.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let target = target.clone();
                    move |this, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        this.focus.focus(w, cx);
                        cx.emit(PaneEvent::Activated);
                        this.state.select_context_folder(&target);
                        this.open_file_menu(e.position, false, w, cx);
                        w.prevent_default();
                    }
                }),
            )
            .on_drag(
                EntryDrag::new(
                    vec![native(&entry.path)],
                    self.client,
                    super::DragSource {
                        pane: cx.entity_id(),
                        miller: true,
                    },
                ),
                move |d: &EntryDrag, pointer, _, cx| {
                    crate::ui::mutations::drag_started(d, cx);
                    let picture = Some(picture.clone());
                    cx.new(|_| {
                        super::drag_ghost::DragGhost::new(d.paths.len(), &ghost, picture, pointer)
                    })
                },
            )
            .external_drag_payload::<EntryDrag>(|d, _, _| {
                let files = d.paths.iter().map(|p| (p.clone(), p.is_dir()));
                Some(ExternalDragPayload::Files(FileDragPaths::new(files)))
            });
        self.drop_into(row, entry.path, cx).into_any_element()
    }
}

impl PaneView {
    /// The columns for the workspace's left island (`millerHoistedToIsland`,
    /// #434): drawn there instead of inline while `hoist` holds.
    pub fn hoisted_miller(
        &mut self,
        hoist: bool,
        tk: &Tokens,
        lt: &crate::domain::layout::LayoutTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.miller_hoisted = hoist;
        if hoist {
            self.render_miller(tk, lt, cx)
        } else {
            None
        }
    }

    pub(super) fn miller_changes_seen(&self) -> u64 {
        self.miller.changes_seen
    }

    /// A key outcome on a focused entry: a press goes into its folder, as
    /// a click does. The pane's Enter (Open) and Space (Preview) never see
    /// the key: their bindings exclude the entry's `KeyedControl` context,
    /// and no ancestor listens for raw keys, so nothing is stopped here
    /// (`preview-command.spec` "Miller folder Enter/Space").
    fn miller_key(&mut self, outcome: KeyOutcome, target: &str, cx: &mut Context<Self>) {
        if outcome == KeyOutcome::Press {
            self.navigate(target, cx);
        }
    }

    /// Each frame: disarms a Space whose entry lost focus, and notes the
    /// entry that shows the keyboard ring.
    pub(super) fn miller_focus_frame(&mut self, window: &Window, cx: &App) {
        let focus = self.miller.focus.borrow();
        self.miller.keys =
            crate::ui::button_focus(std::mem::take(&mut self.miller.keys), window, |p| {
                focus.get(p).is_some_and(|h| h.is_focused(window))
            });
        self.miller_ring = focus
            .iter()
            .find(|(_, h)| super::FocusRing::focus_visible(h, window, cx))
            .map(|(p, _)| p.clone());
    }

    /// The focused entry's folder, if an entry holds the keyboard.
    pub fn miller_focus(&self, path: &str) -> Option<FocusHandle> {
        self.miller.focus.borrow().get(path).cloned()
    }
}
