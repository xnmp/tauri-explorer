//! Miller columns: the ancestor folders of the browsed one, as columns left
//! of the file list (`MillerColumns.svelte`, #229). With Folder Peek on, the
//! last column is a folder tree anchored at a stable root (#2625); outer
//! columns (and all columns when Folder Peek is off) stay flat ancestor lists.
//! The layer count is the pane's own choice or the Settings count
//! ([`miller::effective_layers`]); the listings and their freshness live in
//! [`MillerListings`].

use std::collections::HashMap;

use crate::ui::tooltip::TooltipExt as _;
use explorer_platform::files::emptiness::directory_is_empty;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::inline_panel::Panel;
use super::spring::Zone;
use super::{EntryDrag, PaneEvent, PaneView};
use crate::domain::commands::CommandId;
use crate::domain::folder_peek::PeekRows;
use crate::domain::miller::{self, ColumnEntry, ColumnSpec};
use crate::domain::paths;
use crate::domain::wire::native;
use crate::model::miller::{MillerListings, Probe};
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::icons::entry_icon;
use crate::ui::keyed;
use crate::ui::theme::Tokens;

/// How much of the first column's left edge a dragged folder splits the pane
/// at, in design px.
const EDGE_STRIP: f32 = 24.;

/// Payload while dragging the panel's right edge.
#[derive(Clone)]
pub struct MillerResize;

pub(super) struct PaneMiller {
    pub listings: MillerListings,
    /// The last [`AppState::dir_changes`] entry this pane applied.
    changes_seen: u64,
    /// Each shown flat-column entry's focus, a Tab stop as the WebView's
    /// `<button class="col-entry">` is.
    pub(super) focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    /// The folder tree's single Tab stop (#2625).
    pub(super) tree_focus: FocusHandle,
    /// Path of the keyboard-focused row inside the folder tree.
    pub(super) tree_cursor: Option<String>,
    /// Folder to scroll into view in the tree once its row appears (scrolls
    /// only if out of view).
    pub(super) pending_reveal: Option<String>,
    /// Each shown column's scroll, by its folder (`.col-entries`).
    pub(super) scrolls: std::cell::RefCell<HashMap<String, ScrollHandle>>,
    /// The separator after the columns (`ResizeHandle.svelte`).
    pub(super) resize: super::inline_panel::PanelResize,
}

impl PaneMiller {
    pub fn new(changes_seen: u64, cx: &mut App) -> Self {
        Self {
            listings: MillerListings::default(),
            changes_seen,
            focus: Default::default(),
            tree_focus: cx.focus_handle().tab_stop(true),
            tree_cursor: None,
            pending_reveal: None,
            scrolls: Default::default(),
            resize: super::inline_panel::PanelResize::new(cx),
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

    /// The entries', tree's and separator's focus handles (the pane's focus
    /// regions).
    pub(super) fn focus_handles(&self) -> Vec<FocusHandle> {
        let entries = self.focus.borrow().values().cloned().collect::<Vec<_>>();
        entries
            .into_iter()
            .chain([self.tree_focus.clone(), self.resize.focus.clone()])
            .collect()
    }
}

/// A column as drawn: its spec and either its flat entries or its folder tree.
enum ColumnBody {
    Flat(Option<Vec<ColumnEntry>>),
    Tree(Option<PeekRows<ColumnEntry>>),
}

struct Column {
    spec: ColumnSpec,
    body: ColumnBody,
}

impl PaneView {
    /// The layer count this pane shows.
    pub fn miller_layers(&self, cx: &App) -> u8 {
        miller::effective_layers(self.state.miller, AppState::get(cx).settings.miller_layers)
    }

    /// Whether a shown Miller column (or expanded tree folder) lists `path`
    /// (`MillerColumns.svelte`'s drag `isListed`).
    pub(super) fn miller_lists(&self, path: &str) -> bool {
        let listings = &self.miller.listings;
        listings.shown().iter().any(|column| {
            listings
                .entries(column)
                .is_some_and(|entries| entries.iter().any(|e| e.path == path))
        })
    }

    /// `view.millerLayers0..3` and `view.toggleMillerColumns` on this pane.
    /// The count chosen is saved for the next toggle, in any pane (#2436);
    /// a file picker's column is its own switch.
    pub(super) fn run_miller(&mut self, id: CommandId, cx: &mut Context<Self>) {
        let was_off = self.miller_layers(cx) == 0;
        let settings = &AppState::get(cx).settings;
        let layers = match id {
            CommandId::MillerLayers0 => 0,
            CommandId::MillerLayers1 => 1,
            CommandId::MillerLayers2 => 2,
            CommandId::MillerLayers3 => 3,
            _ => miller::toggled(
                self.state.miller,
                settings.miller_layers,
                settings.miller_layers_preferred,
            ),
        };
        self.state.miller = Some(layers);
        if was_off && layers > 0 {
            let root = miller::default_root(self.state.path());
            self.state.set_miller_root(root);
            self.request_miller_reveal(self.state.path().to_string());
        }
        let keep = self.state.picking().is_none();
        if keep && layers > 0 && layers != settings.miller_layers_preferred {
            AppState::update_settings(cx, |s| s.prefer_miller_layers(layers));
        }
        self.sync_miller(cx);
    }

    /// The columns to show: none while the commit graph replaces the list.
    pub(super) fn miller_specs(&self, cx: &App) -> Vec<ColumnSpec> {
        if self.graph().is_some() {
            return Vec::new();
        }
        let layers = self.miller_layers(cx);
        if self.miller_tree_enabled(cx) {
            miller::columns_from_root(self.state.miller_root(), self.state.path(), layers)
        } else {
            miller::columns(self.state.path(), layers)
        }
    }

    /// Brings the listings, watches and emptiness answers in line with the
    /// columns (and any expanded tree folders) the pane should show. Cheap
    /// when nothing changed.
    pub(super) fn sync_miller(&mut self, cx: &mut Context<Self>) {
        let specs = self.miller_specs(cx);
        let mut paths: Vec<String> = specs.iter().map(|c| c.path.clone()).collect();
        if self.miller_tree_enabled(cx) {
            if let Some(last) = specs.last() {
                if let Some(tree) = self.build_miller_tree(&last.path, cx) {
                    for open in tree.open {
                        if !paths.contains(&open) {
                            paths.push(open);
                        }
                    }
                }
            }
        }
        if paths.as_slice() != self.miller.listings.shown() {
            let now = cx.background_executor().now();
            let loads = self
                .miller
                .listings
                .show(&paths, &mut self.state.folders, now);
            // Watched before read (`update_folder_watches`).
            for load in self.update_folder_watches(loads, cx) {
                self.spawn_folder_read(load, cx);
            }
        }
        self.probe_miller(cx);
    }

    /// A folder read landed in the pane's folder cache: a column or expanded
    /// tree folder showing it takes its folders, prunes vanished expansions,
    /// watches newly reachable children, and asks about emptiness.
    pub(super) fn miller_landed(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.miller.listings.landed(path, &self.state.folders) {
            if let Some(entries) = self.miller.listings.entries(path) {
                self.state
                    .miller_expanded
                    .prune(path, |child| entries.iter().any(|e| e.path == child));
                // If the Miller root itself disappeared from its parent column
                // (deleted or renamed), refresh so the pane falls back cleanly.
                if let Some(root) = self.state.miller_root().map(str::to_string) {
                    if paths::parent(&root).as_deref() == Some(path)
                        && !entries.iter().any(|e| e.path == root)
                    {
                        self.refresh(cx);
                    }
                }
            }
            self.sync_miller(cx);
        } else if self.state.miller_root() == Some(path)
            && matches!(
                self.state.folders.level(path),
                Some(crate::model::folders::Level::Error(msg)) if msg == "Folder not found"
            )
        {
            self.refresh(cx);
        }
    }

    /// Asks which folders of each shown column (and expanded tree folder) are
    /// empty under the current hidden-file setting: "hide empty" leaves them
    /// out, and otherwise they are ghosted like an empty folder in the list.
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

    /// A watched column changed on disk: re-read it shortly
    /// ([`PaneView::folder_changed`]).
    pub(super) fn miller_watch_event(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.miller.listings.mark_dirty(path) {
            self.release_folder(path);
        }
        self.folder_changed(path, cx);
    }

    pub(super) fn miller_changed(&mut self, path: &str, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        match self
            .miller
            .listings
            .changed(path, &mut self.state.folders, now)
        {
            Some(load) => self.spawn_folder_read(load, cx),
            None => self.release_folder(path),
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
        for dir in &fresh {
            self.release_within(dir);
        }
        // Open Folder Peeks below it rescan the same way.
        for dir in fresh
            .iter()
            .filter(|d| *d != &here && crate::domain::paths::is_within(d, &here))
        {
            self.folder_changed(dir, cx);
        }
        // In 1-layer mode `parent(root)` is not a shown column; if another
        // pane deleted or renamed `root` inside `parent(root)`, re-read `root`
        // so a vanished root triggers fallback promptly (#2625).
        if let Some(root) = self.state.miller_root().map(str::to_string) {
            if paths::parent(&root).is_some_and(|p| fresh.contains(&p)) && !fresh.contains(&root) {
                self.miller_changed(&root, cx);
            }
        }
        for dir in fresh {
            self.miller_changed(&dir, cx);
        }
    }

    /// The panel, or `None` when the pane shows no columns.
    pub(super) fn render_miller(
        &mut self,
        tk: &Tokens,
        lt: &crate::domain::layout::LayoutTokens,
        window: &mut Window,
        rendered: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_miller(cx);
        let specs = self.miller_specs(cx);
        if specs.is_empty() {
            return None;
        }
        let tree_on = self.miller_tree_enabled(cx);
        let count = specs.len();
        let state = AppState::get(cx);
        let settings = &state.settings;
        let (show_hidden, hide_empty) = (self.state.show_hidden(), settings.miller_hide_empty);
        let (manual, show_manual) = (&state.manual_hidden, settings.show_manually_hidden);
        let listings = &self.miller.listings;
        let mut flat_shown: std::collections::HashSet<String> = std::collections::HashSet::new();
        let columns: Vec<Column> = specs
            .into_iter()
            .enumerate()
            .map(|(i, spec)| {
                let is_tree = tree_on && i + 1 == count;
                let body = if is_tree {
                    ColumnBody::Tree(self.build_miller_tree(&spec.path, cx))
                } else {
                    let entries = listings.entries(&spec.path).map(|all| {
                        let shown: Vec<ColumnEntry> = miller::visible(
                            all,
                            show_hidden,
                            |name| !show_manual && manual.is_hidden(&spec.path, name),
                            hide_empty,
                            |p| listings.is_empty(p, show_hidden),
                            &spec.active_child,
                        )
                        .into_iter()
                        .cloned()
                        .collect();
                        for e in &shown {
                            flat_shown.insert(e.path.clone());
                        }
                        shown
                    });
                    ColumnBody::Flat(entries)
                };
                Column { spec, body }
            })
            .collect();
        let root_and_tree = match columns.last() {
            Some(Column {
                spec,
                body: ColumnBody::Tree(Some(tree)),
            }) => Some((spec.path.as_str(), tree)),
            _ => None,
        };
        self.prepare_miller_tree_render(tree_on, root_and_tree, window, cx);
        {
            self.miller
                .focus
                .borrow_mut()
                .retain(|p, _| flat_shown.contains(p));
            self.miller
                .scrolls
                .borrow_mut()
                .retain(|p, _| columns.iter().any(|c| &c.spec.path == p));
        }
        let id = self.id;
        // Inline, the pane's row resolved the width (a narrow pane shrinks
        // it, `domain::inline_panels`); in the island it is the preference.
        let width = rendered.unwrap_or_else(|| self.panel_width(Panel::Miller, cx));
        let panel = div()
            .id(SharedString::from(format!("miller-{id}")))
            .flex()
            .flex_none()
            .w(tk.px(width))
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
                    .map(|(i, c)| self.render_miller_column(i, i + 1 == count, c, tk, window, cx)),
            );
        Some(
            self.with_panel_handle(panel, Panel::Miller, MillerResize, tk, lt, window, cx)
                .test_support()
                .into_any_element(),
        )
    }

    fn render_miller_column(
        &self,
        i: usize,
        last: bool,
        column: Column,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Column { spec, body } = column;
        let id = self.id;
        let full_path = spec.path.clone();
        let is_tree = matches!(body, ColumnBody::Tree(_));
        let root_active = is_tree && self.state.path() == spec.path;
        let header_bar = self
            .layout
            .as_ref()
            .and_then(|lt| lt.row_style.other_selected.fg)
            .filter(|_| root_active)
            .map(|ink| (tk.c(|t| t.accent), tk.on_accent(ink)));
        let header = div()
            .id(SharedString::from(format!("miller-header-{id}-{i}")))
            .test_support()
            .aria_selected(root_active)
            // `title={column.path}`.
            .gtk_tooltip(full_path.clone())
            .flex_none()
            .px(tk.px(8.))
            .py(tk.px(6.))
            // `.col-header { font-size: var(--font-size-caption) }`, 11px
            // (`+page.svelte`), on the body's 1.5 line (`<div>`s inherit
            // it): 6px + 16.5px + 6px = 28.5px tall. 10px on a 1.2 line made
            // it 24px and every entry 4.5px high (PIX-1213 e, `MILLER-T1`).
            .text_size(tk.text_px(11.))
            .letter_spacing(tk.tracking(crate::ui::theme::WIDE_TRACKING_EM, 11.))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.c(|t| t.text_tertiary))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            // The list's column headers, where the layout has 3D edges.
            .map(|d| bevel::strip(d, tk))
            .when_some(tk.bevel, |d, b| {
                d.letter_spacing(px(0.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(crate::ui::theme::hsla(b.idle_ink))
            })
            .when(root_active, |d| match (&tk.bevel, header_bar) {
                (Some(b), _) => d
                    .bg(bevel::caption_fill(true, b))
                    .text_color(crate::ui::theme::hsla(b.caption_ink)),
                (None, Some((fill, on))) => d.bg(fill).text_color(on.c(|t| t.text_primary)),
                (None, None) if self.miller_hoisted => d
                    // Keep clear of the island's top rounded corners (GPUI does
                    // not clip children to rounded corners).
                    .mt(tk.px(4.))
                    .mx(tk.px(4.))
                    .px(tk.px(4.))
                    .py(tk.px(4.))
                    .rounded(tk.radius(10.))
                    .bg(tk.c(|t| t.accent.mix_transparent(14.0)))
                    .text_color(tk.c(|t| t.accent)),
                (None, None) => d
                    .mx(tk.px(4.))
                    .px(tk.px(4.))
                    .rounded(tk.radius(6.))
                    .bg(tk.c(|t| t.accent.mix_transparent(14.0)))
                    .text_color(tk.c(|t| t.accent)),
            })
            .child({
                let name = match tk.bevel {
                    Some(_) => spec.name.clone(),
                    None => spec.name.to_uppercase(),
                };
                name.clone().test_text(name)
            });
        let loading = || {
            div()
                .p(tk.px(8.))
                .flex()
                .justify_center()
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .child("...")
                .into_any_element()
        };
        let body_el = match body {
            ColumnBody::Flat(None) | ColumnBody::Tree(None) => loading(),
            // `.col-entries { overflow-y: auto; padding: 0 4px 4px }`: the
            // thin bar, and its 8px gutter once the entries overflow.
            ColumnBody::Flat(Some(entries)) => {
                let scroll = self
                    .miller
                    .scrolls
                    .borrow_mut()
                    .entry(spec.path.clone())
                    .or_default()
                    .clone();
                let list = div()
                    .id(SharedString::from(format!("miller-entries-{id}-{i}")))
                    .test_support()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .px(tk.px(4.))
                    .when(crate::ui::scrollbar::shows(&scroll, true), |d| {
                        d.pr(tk.px(4. + tk.scrollbar().gutter))
                    })
                    .pb(tk.px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .children(entries.into_iter().map(|e| {
                        self.render_miller_entry(e, &spec.active_child, tk, window, cx)
                    }));
                div()
                    .flex_1()
                    .min_h_0()
                    .child(crate::ui::scrollbar::with_vertical(
                        list,
                        SharedString::from(format!("miller-vbar-{id}-{i}")),
                        &scroll,
                        tk,
                    ))
                    .into_any_element()
            }
            ColumnBody::Tree(Some(tree)) => {
                self.render_miller_tree_body(i, &spec.path, tree, tk, cx)
            }
        };
        // The columns stand at the pane's left edge, which a dragged folder
        // splits: behind the entries, the column leaves it a strip.
        let splits = i == 0
            && self.state.picking().is_none()
            && (cx.active_drag_value::<EntryDrag>()).is_some_and(|d| d.lone_folder().is_some());
        let edge = splits.then(|| {
            let strip = div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(tk.px(EDGE_STRIP))
                .occlude();
            self.spring_zone(strip, spec.path.clone(), Zone::Edge, cx)
        });
        let column = div()
            .id(SharedString::from(format!("miller-col-{id}-{i}")))
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .overflow_hidden()
            .children(edge)
            .when(!last, |d| d.border_r_1().border_color(tk.c(|t| t.divider)))
            .child(header)
            .child(body_el);
        // A drop on a column's background goes into that column's folder
        // (A:024, `miller-background`).
        self.drop_into(column, spec.path, cx).into_any_element()
    }

    fn render_miller_entry(
        &self,
        entry: ColumnEntry,
        active_child: &str,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = entry.path == active_child;
        // The layout's solid bar (Terminal), or an accent wash.
        let wash = tk.c(|t| t.accent.mix_transparent(14.0));
        let bar = self
            .layout
            .as_ref()
            .and_then(|lt| lt.row_style.other_selected.fg)
            .filter(|_| active)
            .map(|ink| (tk.c(|t| t.accent), tk.on_accent(ink)));
        let tk = &bar.map_or(*tk, |(_, on)| on);
        let fill = bar.map_or(wash, |(fill, _)| fill);
        let radius = tk.radius(if bar.is_some() { 0. } else { 8. });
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
            folder: None,
        };
        let target = entry.path.clone();
        let focus = self.miller.entry_focus(&entry.path, cx);
        // `:focus-visible`'s 2px focus-stroke outline, 2px inset.
        let ring = self.miller_ring.as_deref() == Some(entry.path.as_str());
        let row = div()
            .id(SharedString::from(format!("miller-entry-{}", entry.path)))
            .test_support()
            .relative()
            .children(ring.then(|| {
                div()
                    .id("miller-focus-ring")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .rounded(tk.radius(8.))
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
            .rounded(radius)
            .text_size(tk.text_px(13.))
            // `.col-entry` is a `<button>`.
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .line_height(relative(1.2))
            .text_color(tk.c(|t| t.text_primary))
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.bg(fill).font_weight(FontWeight::MEDIUM)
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
                    .child(entry_icon(
                        tk,
                        &entry.name,
                        true,
                        entry.is_git_repo,
                        entry.is_symlink,
                        16.,
                        cx,
                    )),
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
                    .child(super::distinct_text::name(&entry.name, entry.diff_at)),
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
                        this.open_file_menu(e.position, false, Some(target.clone()), w, cx);
                        w.prevent_default();
                    }
                }),
            )
            .on_drag(
                EntryDrag::new(
                    true,
                    self.client,
                    super::DragSource {
                        pane: cx.entity_id(),
                        miller: true,
                    },
                ),
                {
                    let (ghost, picture) = (ghost.clone(), picture.clone());
                    let dragged = native(&entry.path);
                    move |d: &EntryDrag, pointer, _, cx| {
                        d.begin(vec![dragged.clone()], cx);
                        let picture = Some(picture.clone());
                        cx.new(|_| {
                            super::drag_ghost::DragGhost::new(
                                d.paths().len(),
                                &ghost,
                                picture,
                                pointer,
                            )
                        })
                    }
                },
            )
            .external_drag_payload::<EntryDrag>(move |d, w, cx| {
                let viewer = d.source.pane;
                let payload =
                    super::drag_ghost::os_payload(d.paths(), &ghost, Some(&picture), viewer, w, cx);
                Some(payload)
            });
        // Pressed, it goes into its folder (a jump: rebuilds the tree root
        // around that folder when clicking an outer column). The pane's Enter
        // (Open) and Space (Preview) leave a keyed control its keys.
        let press = keyed::press(cx, move |this, _, cx| this.navigate(&target, cx));
        let stop = keyed::Stop {
            id: format!("miller-entry-{}-{}", self.id, entry.path).into(),
            radius: tk.px(8.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let unringed = super::unringed(tk);
        let row = keyed::control_on(row, Some(&focus), stop, press, &unringed, window, cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.miller_hoisted = hoist;
        if hoist {
            self.render_miller(tk, lt, window, None, cx)
        } else {
            None
        }
    }

    pub(super) fn miller_changes_seen(&self) -> u64 {
        self.miller.changes_seen
    }

    /// Each frame: notes the flat-column entry that shows the keyboard ring.
    /// (The tree's own ring is resolved inside `render_miller` from the built
    /// tree so hoisted `miller-island` renders never lag a frame.)
    pub(super) fn miller_focus_frame(&mut self, window: &Window, cx: &App) {
        let focus = self.miller.focus.borrow();
        if let Some(path) = focus
            .iter()
            .find(|(_, h)| super::FocusRing::focus_visible(h, window, cx))
            .map(|(p, _)| p.clone())
        {
            self.miller_ring = Some(path);
        } else if !self.miller_tree_enabled(cx)
            || !super::FocusRing::focus_visible(&self.miller.tree_focus, window, cx)
        {
            self.miller_ring = None;
        }
    }

    /// The focused entry's folder, if a flat column entry holds the keyboard.
    pub fn miller_focus(&self, path: &str) -> Option<FocusHandle> {
        self.miller.focus.borrow().get(path).cloned()
    }

    /// The Miller folder tree's single Tab stop (#2625).
    pub fn miller_tree_focus(&self) -> FocusHandle {
        self.miller.tree_focus.clone()
    }

    /// The scroll handle of the Miller column showing `path`, if any.
    pub fn miller_scroll(&self, path: &str) -> Option<ScrollHandle> {
        self.miller.scrolls.borrow().get(path).cloned()
    }
}
