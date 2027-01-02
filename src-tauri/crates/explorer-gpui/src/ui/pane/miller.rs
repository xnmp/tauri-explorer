//! Miller columns: the ancestor folders of the browsed one, as columns left
//! of the file list (`MillerColumns.svelte`, #229). The layer count is the
//! pane's own choice or the Settings count ([`miller::effective_layers`]);
//! the listings and their freshness live in [`MillerListings`]. With Folder
//! Peek on, the last column is a tree (`super::miller_tree`).

use std::collections::HashMap;

use crate::ui::tooltip::TooltipExt as _;
use explorer_platform::files::emptiness::directory_is_empty;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::inline_panel::Panel;
use super::miller_entry::Place;
use super::miller_tree::Tree;
use super::spring::Zone;
use super::{EntryDrag, PaneEvent, PaneView};
use crate::domain::commands::CommandId;
use crate::domain::miller::{self, ColumnEntry, ColumnSpec};
use crate::domain::miller_tree::{self, Here};
use crate::domain::wire::native;
use crate::model::miller::{MillerListings, Probe};
use crate::ui::app_state::AppState;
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
    /// Each shown entry's focus, a Tab stop as the WebView's `<button
    /// class="col-entry">` is.
    focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    /// Each shown column's scroll, by its folder (`.col-entries`).
    scrolls: std::cell::RefCell<HashMap<String, ScrollHandle>>,
    /// The last column, while it is a tree.
    pub(super) tree: Tree,
    /// The separator after the columns (`ResizeHandle.svelte`).
    pub(super) resize: super::inline_panel::PanelResize,
}

impl PaneMiller {
    pub fn new(changes_seen: u64, cx: &mut App) -> Self {
        Self {
            listings: MillerListings::default(),
            changes_seen,
            focus: Default::default(),
            scrolls: Default::default(),
            tree: Tree::new(cx),
            resize: super::inline_panel::PanelResize::new(cx),
        }
    }

    /// `path`'s entry focus, made on first use.
    pub(super) fn entry_focus(&self, path: &str, cx: &mut App) -> FocusHandle {
        self.focus
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// The entries' and the separator's focus handles (the pane's focus
    /// regions).
    pub(super) fn focus_handles(&self) -> Vec<FocusHandle> {
        let entries = self.focus.borrow().values().cloned().collect::<Vec<_>>();
        entries
            .into_iter()
            .chain([self.tree.focus.clone(), self.resize.focus.clone()])
            .collect()
    }
}

/// A column as drawn: its spec and the folders it shows.
struct Column {
    spec: ColumnSpec,
    body: Body,
}

enum Body {
    Unread,
    Folders(Vec<ColumnEntry>),
    Tree,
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
    /// The count chosen is saved for the next toggle, in any pane (#2436);
    /// a file picker's column is its own switch.
    pub(super) fn run_miller(&mut self, id: CommandId, cx: &mut Context<Self>) {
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
        match self
            .state
            .miller_root()
            .filter(|_| self.has_miller_tree(cx))
        {
            Some(root) => miller_tree::columns(&root, self.state.path(), layers),
            None => miller::columns(self.state.path(), layers),
        }
    }

    /// Whether the last column is a tree (#2625, #2645).
    fn has_miller_tree(&self, cx: &App) -> bool {
        self.miller_layers(cx) > 0 && AppState::get(cx).settings.miller_folder_peek
    }

    /// Brings the listings, watches and emptiness answers in line with the
    /// columns the pane should show. Cheap when nothing changed.
    pub(super) fn sync_miller(&mut self, cx: &mut Context<Self>) {
        let mut paths: Vec<String> = self.miller_specs(cx).into_iter().map(|c| c.path).collect();
        self.state.miller_tree = self.has_miller_tree(cx);
        if let Some(root) = paths.pop_if(|_| self.state.miller_tree) {
            paths.extend(miller_tree::levels(&root, self.state.miller_open.paths()));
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

    /// A folder read landed in the pane's folder cache: a column showing it
    /// takes its folders, and asks about their emptiness.
    pub(super) fn miller_landed(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.miller.listings.landed(path, &self.state.folders) {
            // What went from the disk is open no more.
            let folders = self.miller.listings.entries(path).unwrap_or_default();
            let listed = |folder: &str| folders.iter().any(|e| e.path == folder);
            self.state.miller_open.prune(path, listed);
            self.probe_miller(cx);
        }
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
        for dir in fresh {
            self.miller_changed(&dir, cx);
        }
    }

    /// The panel, or `None` when the pane shows no columns.
    pub(in crate::ui) fn render_miller(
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
        let tree = (specs.last().cloned()).filter(|_| self.state.miller_tree);
        if let Some(spec) = &tree {
            self.refresh_miller_tree(spec, cx);
        }
        let state = AppState::get(cx);
        let settings = &state.settings;
        let (show_hidden, hide_empty) = (self.state.show_hidden(), settings.miller_hide_empty);
        let (manual, show_manual) = (&state.manual_hidden, settings.show_manually_hidden);
        let listings = &self.miller.listings;
        let columns: Vec<Column> = specs
            .into_iter()
            .map(|spec| {
                let Some(all) = listings.entries(&spec.path) else {
                    return Column {
                        spec,
                        body: Body::Unread,
                    };
                };
                if tree.as_ref() == Some(&spec) {
                    return Column {
                        spec,
                        body: Body::Tree,
                    };
                }
                let entries = {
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
                };
                Column {
                    spec,
                    body: Body::Folders(entries),
                }
            })
            .collect();
        {
            let shown: std::collections::HashSet<&str> = columns
                .iter()
                .flat_map(|c| match &c.body {
                    Body::Folders(entries) => entries.as_slice(),
                    Body::Unread | Body::Tree => &[],
                })
                .map(|e| e.path.as_str())
                .collect();
            self.miller
                .focus
                .borrow_mut()
                .retain(|p, _| shown.contains(p.as_str()));
            self.miller
                .scrolls
                .borrow_mut()
                .retain(|p, _| columns.iter().any(|c| &c.spec.path == p));
        }
        let count = columns.len();
        let id = self.id;
        let apart = lt.cutout.filter(|_| self.cutout.apart);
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
            // its own island (or cutout openings) the gap does.
            .when(!self.miller_hoisted && lt.cutout.is_none(), |d| {
                d.border_r_1().border_color(tk.c(|t| t.divider))
            })
            .when_some(apart, |d, c| {
                d.border_r(tk.px(super::cutout::PANEL_GAP))
                    .border_color(crate::ui::theme::hsla(c.frame))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, w, cx| {
                    this.focus.focus(w, cx);
                    cx.emit(PaneEvent::Activated);
                }),
            )
            .children(columns.into_iter().enumerate().map(|(i, c)| {
                let col = self.render_miller_column(i, i + 1 == count, c, tk, lt, window, cx);
                if let Some(cutout) = apart {
                    if i + 1 < count {
                        return div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .border_r(tk.px(super::cutout::PANEL_GAP))
                            .border_color(crate::ui::theme::hsla(cutout.frame))
                            .child(col)
                            .into_any_element();
                    }
                }
                col
            }));
        Some(
            self.with_panel_handle(panel, Panel::Miller, MillerResize, tk, lt, window, cx)
                .test_support()
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_miller_column(
        &self,
        i: usize,
        last: bool,
        column: Column,
        tk: &Tokens,
        lt: &crate::domain::layout::LayoutTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Column { spec, body } = column;
        let apart = lt.cutout.filter(|_| self.cutout.apart);
        // Highlight the tree column's root header (#2647), more strongly when
        // the pane is in the root itself (which has no row).
        let is_tree = matches!(body, Body::Tree);
        let lit = is_tree && self.miller.tree.here == Here::Root;
        let bar = self
            .layout
            .as_ref()
            .and_then(|lt| lt.row_style.other_selected.fg)
            .filter(|_| lit)
            .map(|ink| (tk.c(|t| t.accent), tk.on_accent(ink)));
        let island = (self.layout.as_ref())
            .filter(|_| self.miller_hoisted)
            .map(|lt| tk.radius(lt.miller.radius));
        let id = self.id;
        let full_path = spec.path.clone();
        let header = div()
            .id(SharedString::from(format!("miller-header-{id}-{i}")))
            .test_support()
            // `title={column.path}`.
            .gtk_tooltip(full_path.clone())
            .flex_none()
            // In line with the entries, inset in an opening's rounded corners.
            .px(tk.px(if lt.cutout.is_some() { 17. } else { 8. }))
            .pt(tk.px(if lt.cutout.is_some() { 10. } else { 6. }))
            .pb(tk.px(6.))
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
            .map(|d| crate::ui::bevel::strip(d, tk))
            .when_some(tk.bevel, |d, b| {
                d.letter_spacing(px(0.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(crate::ui::theme::hsla(b.idle_ink))
            })
            .when(is_tree && !lit, |d| {
                d.bg(tk.c(|t| t.accent.mix_transparent(8.0)))
                    .text_color(tk.c(|t| t.accent))
            })
            .when(lit, |d| match bar {
                Some((fill, on)) => d.bg(fill).text_color(on.c(|t| t.text_primary)),
                None => d
                    .bg(tk.c(|t| t.accent.mix_transparent(14.0)))
                    .text_color(tk.c(|t| t.accent)),
            })
            // In an opening shared with the files it lies in from the line
            // beside it, as the entries do.
            .when(lt.cutout.is_some() && apart.is_none(), |d| {
                d.mx(tk.px(8.))
                    .mt(tk.px(8.))
                    .mb(tk.px(4.))
                    .px(tk.px(9.))
                    .py(tk.px(4.))
                    .rounded(tk.radius(lt.row_style.radius))
            })
            // At the top of an island of their own, they turn its corners.
            .when_some(island, |d, r| {
                d.when(i == 0, |d| d.rounded_tl(r))
                    .when(last, |d| d.rounded_tr(r))
            })
            .child({
                let name = if lt.miller_caps && tk.bevel.is_none() {
                    spec.name.to_uppercase()
                } else {
                    spec.name.clone()
                };
                name.clone().test_text(name)
            });
        let body = match body {
            Body::Tree => self.render_miller_tree(i, tk, cx),
            Body::Unread => div()
                .p(tk.px(8.))
                .flex()
                .justify_center()
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .child("...")
                .into_any_element(),
            // `.col-entries { overflow-y: auto; padding: 0 4px 4px }`: the
            // thin bar, and its 8px gutter once the entries overflow.
            Body::Folders(entries) => {
                let scroll = self
                    .miller
                    .scrolls
                    .borrow_mut()
                    .entry(spec.path.clone())
                    .or_default()
                    .clone();
                let pad = if lt.cutout.is_some() { 8. } else { 4. };
                let list = div()
                    .id(SharedString::from(format!("miller-entries-{id}-{i}")))
                    .test_support()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .px(tk.px(pad))
                    .when(crate::ui::scrollbar::shows(&scroll, true), |d| {
                        d.pr(tk.px(pad + tk.scrollbar().gutter))
                    })
                    .pb(tk.px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .children(entries.into_iter().map(|e| {
                        let active = e.path == spec.active_child;
                        self.render_miller_entry(e, active, Place::Column, tk, window, cx)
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
            .when(!last && apart.is_none(), |d| {
                d.border_r_1().border_color(tk.c(|t| t.divider))
            })
            .child(header)
            .child(body);
        // A drop on a column's background goes into that column's folder
        // (A:024, `miller-background`).
        let col = self.drop_into(column, spec.path, cx).into_any_element();
        if let Some(cutout) = apart {
            crate::ui::cutout::opening(
                SharedString::from(format!("miller-cutout-{id}-{i}")),
                cutout,
                false,
                lt.app.color,
                Default::default(),
                Default::default(),
                col,
                tk,
            )
            .flex_1()
            .min_w_0()
            .into_any_element()
        } else {
            col
        }
    }
}

impl PaneView {
    /// The width the columns are set to.
    pub(in crate::ui) fn miller_width(&self, cx: &App) -> f32 {
        self.panel_width(Panel::Miller, cx)
    }

    pub(super) fn miller_changes_seen(&self) -> u64 {
        self.miller.changes_seen
    }

    /// Each frame: notes the entry that shows the keyboard ring.
    pub(super) fn miller_focus_frame(&mut self, window: &Window, cx: &App) {
        let focus = self.miller.focus.borrow();
        self.miller_ring = focus
            .iter()
            .find(|(_, h)| super::FocusRing::focus_visible(h, window, cx))
            .map(|(p, _)| p.clone());
        let tree = &self.miller.tree;
        if super::FocusRing::focus_visible(&tree.focus, window, cx) {
            self.miller_ring = tree.cursor_path().map(str::to_string);
        }
    }

    /// The focused entry's folder, if an entry holds the keyboard.
    pub fn miller_focus(&self, path: &str) -> Option<FocusHandle> {
        self.miller.focus.borrow().get(path).cloned()
    }
}
