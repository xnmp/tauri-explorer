//! The Tiles view. With Folder Peek panels open (#1241) the grid is laid
//! out by `domain::tile_panels`: each open folder's contents sit in a panel
//! in a band below or above its row, or stacked under it, joined to the
//! folder's tile by a tab (a stacked panel's label by a ribbon). Without
//! panels the grid is a plain uniform list.

use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::tile_motion::{GhostTile, TileGhost};
use super::{entry_icon, git_chip, link_badge, name_color, InlineEdit, PaneView, RowTexts};
use crate::domain::folder_peek::{self, PeekRow};
use crate::domain::list_flow::GripKey;
use crate::domain::navigation::{FocusMove, NavKey, NavModifiers, NavOutcome, ViewMode};
use crate::domain::selection::SelectionChange;
use crate::domain::thumbnails;
use crate::domain::tile_grid;
use crate::domain::tile_label;
use crate::domain::tile_outline::{self, PanelOutline, Seg};
use crate::domain::tile_panels::{
    self, Arrow, BandSide, EntryLocation, PanelBox, PanelSource, TileInput, TileKey, TileModel,
    PANEL_PAD_NEAR,
};
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;

/// The grid's side padding.
const GRID_X: f32 = 8.0;
/// The create tile's place in the panels model's top-level order: no entry
/// has this index.
const CREATE_TILE: usize = usize::MAX;
/// The grid's top (and bottom) padding: the scroller's `viewportPadding="8px"`
/// (`TilesView.svelte:91`, `TilePanelsView.svelte:191`). It was 6px, which
/// drew the grid about 3 device px high at 140% (PX-T1).
pub(super) const GRID_TOP: f32 = 8.0;

/// A tile row's snapped edges in the grid's content: its top `y` design px
/// down (the grid's top padding included) and its pitch, each edge rounded
/// as WebKit snaps an absolutely placed row, and as the plain grid places
/// its rows (`UniformList::item_pitch`). Both Tiles layouts place rows by
/// it, so opening or closing a panel moves no row by rounding alone.
pub(super) fn row_edges(y: f32, pitch: f32, tk: &Tokens) -> (Pixels, Pixels) {
    let z = f64::from(tk.scale);
    let edge = |v: f32| (f64::from(v) * z).round() as f32;
    let top = edge(y);
    (px(top), px(edge(y + pitch) - top))
}

/// Payload while dragging a Tiles panel's grip: the panel whose grip it is.
#[derive(Clone)]
pub struct TileGrip {
    pub path: String,
}

impl PaneView {
    /// The panel layout while peeks are open in Tiles.
    pub(super) fn tile_model(&self) -> Option<TileModel> {
        if self.state.view != ViewMode::Tiles {
            return None;
        }
        let tree = self.state.tree()?;
        let rows = &tree.rows.rows;
        // The create tile leads the grid (`NEW_FOLDER_SENTINEL`).
        let mut top = if self.is_creating() {
            vec![CREATE_TILE]
        } else {
            Vec::new()
        };
        let mut index_of: HashMap<&str, usize> = HashMap::new();
        for row in rows {
            if let PeekRow::Entry {
                entry,
                depth: 0,
                path,
                ..
            } = row
            {
                index_of.insert(path.as_str(), top.len());
                top.push(*entry);
            }
        }
        let mut sources: Vec<(u64, PanelSource)> = tree
            .rows
            .groups
            .iter()
            .filter(|g| g.depth == 0)
            .filter_map(|g| {
                let index = *index_of.get(g.path.as_str())?;
                let mut entries = Vec::new();
                let mut message = None;
                for row in &rows[g.start_row..g.end_row.min(rows.len())] {
                    match row {
                        PeekRow::Entry { entry, .. } => entries.push(*entry),
                        PeekRow::LineageGroup { .. } => {}
                        PeekRow::State { message: m, .. } => message = Some(m.clone()),
                    }
                }
                let ordinal = self
                    .state
                    .peek
                    .expanded
                    .ordinal(&g.path)
                    .unwrap_or(u64::MAX);
                Some((
                    ordinal,
                    PanelSource {
                        path: g.path.clone(),
                        index,
                        entries,
                        message,
                    },
                ))
            })
            .collect();
        // Placement runs in opening order, so a new panel never moves one
        // already open.
        sources.sort_by_key(|(o, _)| *o);
        let sources: Vec<PanelSource> = sources.into_iter().map(|(_, s)| s).collect();
        Some(self.build_tile_model(top, &sources))
    }

    /// The plain grid laid out as panels without any: where a motion into
    /// the first panel starts, or out of the last one ends.
    pub(super) fn flat_tile_model(&self) -> TileModel {
        self.build_tile_model((0..self.state.len()).collect(), &[])
    }

    fn build_tile_model(&self, top: Vec<usize>, sources: &[PanelSource]) -> TileModel {
        let columns = self.tile_columns();
        let (width, height) = self.design_viewport();
        let build = |width: f32| {
            tile_panels::build_model(
                top.clone(),
                sources,
                TileInput {
                    columns,
                    width,
                    gap: self.state.tile_layout.gap,
                    tile_height: self.state.tile_layout.height,
                    viewport_height: height,
                },
                &self.state.peek.tile_sides,
                &self.state.peek.tile_heights,
            )
        };
        // The panels fill the row; while the grid scrolls, the scrollbar's
        // strip comes out of it (the grid's columns stay, as in classic
        // Tiles: they follow the pane's width).
        let row = width - 2.0 * GRID_X;
        let model = build(row);
        let total = model.offsets.last().copied().unwrap_or(0.0) + 2.0 * GRID_TOP;
        if total > height {
            build(row - self.gutter)
        } else {
            model
        }
    }

    fn panel_top(&self, path: &str) -> f32 {
        self.peek.panel_scroll.get(path).copied().unwrap_or(0.0)
    }

    /// Tiles keys while panels are open (`resolveTileMove`).
    pub(super) fn tile_panel_nav(
        &self,
        model: &TileModel,
        key: NavKey,
        mods: NavModifiers,
        cursor: Option<usize>,
    ) -> Option<NavOutcome> {
        if mods.alt {
            return None;
        }
        let (key, arrow) = match key {
            NavKey::Up => (TileKey::Arrow(Arrow::Up), true),
            NavKey::Down => (TileKey::Arrow(Arrow::Down), true),
            NavKey::Left => (TileKey::Arrow(Arrow::Left), true),
            NavKey::Right => (TileKey::Arrow(Arrow::Right), true),
            NavKey::Home => (TileKey::Home, false),
            NavKey::End => (TileKey::End, false),
            NavKey::PageUp => (TileKey::PageUp, false),
            NavKey::PageDown => (TileKey::PageDown, false),
        };
        let scroll = |p: &str| self.panel_top(p);
        let index = tile_panels::resolve_tile_move(model, key, mods.ctrl, cursor, &scroll)?;
        Some(NavOutcome::Focus(FocusMove {
            index,
            change: if mods.shift {
                SelectionChange::Extend
            } else if mods.ctrl && arrow {
                SelectionChange::Preserve
            } else {
                SelectionChange::Replace
            },
        }))
    }

    /// Scrolls the grid (and a panel) so entry `pos` shows.
    pub(super) fn reveal_tile(&mut self, pos: usize) {
        self.finish_tile_motion();
        let Some(model) = self.tile_model() else {
            self.rows_scroll
                .scroll_to_item(pos / self.tile_columns().max(1), ScrollStrategy::Nearest);
            return;
        };
        let (y0, y1) = match model.location.get(&pos) {
            None => return,
            Some(EntryLocation::Grid { group, col }) => {
                let r = model.grid_rect(*group, *col);
                (r.y0, r.y1)
            }
            Some(EntryLocation::Panel {
                path,
                group,
                offset,
            }) => {
                let Some(spec) = model.panels.get(path) else {
                    return;
                };
                let row = offset / spec.cols.max(1);
                let top = model.panel_reveal_top(path, row, self.panel_top(path));
                self.peek.panel_scroll.insert(path.clone(), top);
                let Some((_, b)) = model.panel_box(path) else {
                    return;
                };
                let y = model.offsets[*group] + b.top;
                (y, y + b.height)
            }
        };
        let view = self.design_viewport().1;
        let zoom = self.zoom.max(0.01);
        let current = -(self.peek.tiles_scroll.offset().y.to_f64() as f32) / zoom;
        let (y0, y1) = (y0 + GRID_TOP, y1 + GRID_TOP);
        let target = if y0 < current {
            y0 - GRID_TOP
        } else if y1 > current + view {
            y1 - view + GRID_TOP
        } else {
            return;
        };
        self.peek
            .tiles_scroll
            .set_offset(point(px(0.), px(-target.max(0.0) * zoom)));
    }

    /// The plain grid ([`super::reflow::Grid`]).
    fn tile_grid(&self) -> super::reflow::Grid {
        self.grid(self.tile_columns(), |rows| self.grid_overflows(rows))
    }

    /// The plain grid's visible entries' places, for a split's glide
    /// (`reflow`): design px within the list's viewport.
    pub(super) fn tile_places(&self) -> crate::domain::entry_reflow::Positions {
        let grid = self.tile_grid();
        let layout = &self.state.tile_layout;
        let stride = self.classic_tile_width(grid.overflows) + layout.gap;
        self.grid_places(grid, (GRID_X, GRID_TOP), (stride, layout.row_pitch()))
    }

    /// Whether the plain grid's `rows` overflow the list, so the
    /// scrollbar's gutter comes out of the row (`overflow: auto`). Worked
    /// out from the listing and the list's size, as the panels' model is:
    /// read from the extent the last frame painted, a new folder's first
    /// frame kept the old folder's gutter until something else redrew
    /// (USER-5).
    fn grid_overflows(&self, rows: usize) -> bool {
        2.0 * GRID_TOP + rows as f32 * self.state.tile_layout.row_pitch() > self.design_viewport().1
    }

    /// One tile's width in the plain grid: the row inside its padding and
    /// the scrollbar's gutter, shared by the tracks (`tile_grid::track`).
    fn classic_tile_width(&self, overflows: bool) -> f32 {
        let gutter = if overflows { self.gutter } else { 0.0 };
        let row = self.design_viewport().0 - 2.0 * GRID_X - gutter;
        tile_grid::track(row, self.tile_columns(), self.state.tile_layout.gap)
    }

    /// Whether tiles draw the selection underline (`.tile-item`), which
    /// takes its height on every tile, selected or not.
    pub(super) fn tile_bar(&self) -> bool {
        self.layout
            .as_ref()
            .is_none_or(|lt| lt.row_style.other_selected.bar)
    }

    /// A `.tile-item`'s box, shared by the real tiles and the create tile:
    /// a centred column, the size's paddings and side inset, the
    /// icon-to-name gap and the underline's room.
    fn tile_frame<E: Styled>(&self, el: E, tk: &Tokens) -> E {
        let layout = self.state.tile_layout;
        // The 1px transparent top edge (`.tile-item { border: 1px solid
        // transparent }`) is padding here: GPUI's one border colour would
        // draw a selected tile's accent along its top too (PX-T1).
        el.flex()
            .flex_none()
            // Its share of the row the tile sits in (`row_edges`: the
            // row's own snapped edges, `rowHeight` apart), so a box never
            // runs past its row: a Small box is as tall as its row, as
            // WebKit snaps both to the same edges. Its parts, rounded one
            // by one, summed past the row (54 for 52.5 at 50%).
            .h(relative(
                layout.box_height(self.tile_bar()) / layout.row_pitch().max(1.0),
            ))
            .flex_col()
            .items_center()
            .pt(tk.px(layout.pad_top + thumbnails::TILE_TOP_EDGE))
            .pb(tk.px(layout.pad_bottom))
            .px(px(layout.inset_x_device(tk.scale)))
            .gap(tk.px(thumbnails::TILE_ICON_GAP))
            .border_b(if self.tile_bar() {
                tk.px(thumbnails::TILE_SELECTION_BAR)
            } else {
                px(0.)
            })
    }

    /// `InlineNewFolder variant="tiles"`: the create tile in the first cell,
    /// the editor under the tile-sized icon. Its box is `height:
    /// fit-content`, ending under the editor (or the error), while its cell
    /// keeps a real tile's height, as the WebView's grid cell does in a row
    /// of real tiles: an invisible tile frame of the same parts holds it, so
    /// in one column the grid's measured row pitch (from row 0) is a real
    /// row's at every zoom.
    ///
    /// The box is a `.tile-item` inside the tile surface, whose
    /// `.tile-surface :global(.tile-item)` (0,3,0) outranks
    /// `.tile-inline-new-folder` (0,2,0): `background: transparent` hides
    /// the latter's accent tint, the border is 1px transparent with the
    /// 3px `--selection-indicator-width` bottom in every layout (Soft
    /// Cards' row rules match `[data-region="row"]`, which it is not; the
    /// side borders are in `inset_x`), the radius `--radius-md`, and the
    /// surface's `:hover` fill applies.
    fn render_tile_create(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let icon_size = self.state.tile_layout.icon();
        let (icon, error) = self.create_parts(icon_size, tk, cx);
        let (spacer_icon, _) = self.create_parts(icon_size, tk, cx);
        let spacer = self
            .tile_frame(div(), tk)
            .border_color(transparent_black())
            .invisible()
            .child(spacer_icon)
            .when(self.state.tile_layout.show_names, |d| {
                d.child(div().h(tk.px(thumbnails::TILE_NAME_BLOCK)))
            });
        let tile = self
            .tile_frame(div().id("create-row").test_support(), tk)
            // `height: fit-content`: it ends under the editor.
            .h_auto()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .border_b(tk.px(thumbnails::TILE_SELECTION_BAR))
            .border_color(transparent_black())
            .rounded(tk.px(12.))
            .cursor_pointer()
            .hover(|d| d.bg(tk.c(|t| t.hover)))
            .child(icon)
            .children(self.edit_input.as_ref().map(|(field, _)| {
                div()
                    .w_full()
                    .child(self.editor(field, super::EditPlacement::InFlow, cx))
            }))
            .children(error.map(|e| Self::create_error(e, tk)));
        div()
            .relative()
            .w_full()
            .child(spacer)
            .child(tile)
            .into_any_element()
    }

    /// One tile: icon, two-line name and Git chip, with its row gestures.
    fn tile(
        &self,
        pos: usize,
        now: i64,
        tile_width: f32,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ask_empty(pos, cx);
        let texts = self.entry_texts(pos, now, cx)?;
        let selected = self.state.selection.is_selected(&texts.path);
        let editing = matches!(&self.state.edit, Some(InlineEdit::Rename { path, .. }) if *path == texts.path);
        let open = self.state.is_open(&texts.path);
        // An open folder's tile is its panel's tab (spec §9.3).
        let tab = self
            .tile_model_sides()
            .and_then(|sides| sides.get(&texts.path))
            .copied();
        // Without names (#2226) a tile is its icon block alone.
        let show_names = self.state.tile_layout.show_names;
        let label: Option<AnyElement> = show_names.then(|| {
            if editing {
                // The name's own block stays (the tile keeps its height); the
                // box floats over it (A:181).
                self.edit_input
                    .as_ref()
                    .map(|(field, _)| self.editor(field, super::EditPlacement::Tile, cx))
                    .unwrap_or_else(|| div().into_any_element())
            } else {
                // `.name-tiles`: two lines at most, broken as the WebView breaks
                // them (`domain::tile_label`: a word moves whole unless it is
                // wider than a line, and the clamp's ellipsis ends the natural
                // second line). The lines are laid out here, in design px,
                // because GPUI's own wrapping and `line_clamp` do neither.
                //
                // Widths are device px: the label sits inside the rounded
                // insets, so measuring in design px let a line paint wider than
                // its label. The text is measured as it paints: 13px unrounded,
                // in the body's letter spacing (the tile is a `<div>`).
                let width =
                    tile_width * tk.scale - 2.0 * self.state.tile_layout.inset_x_device(tk.scale);
                let lines = label_lines(&texts.name, width, tk, open, cx);
                // `.name-tiles { padding-top: 1px; line-height: 1.4 }`: each
                // line is one 18.2px box, so lines step WebKit's fractional
                // pitch (25.48 at 140%) where GPUI's text line rounds to 25.
                let line = px(thumbnails::TILE_NAME_LINE * tk.scale);
                div()
                    .id(SharedString::from(format!("tile-name-{}", texts.path)))
                    .test_support()
                    .h(tk.px(thumbnails::TILE_NAME_BLOCK))
                    .w_full()
                    .min_w_0()
                    .pt(tk.px(thumbnails::TILE_NAME_PAD_TOP))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_size(tk.text_px(13.))
                    .line_height(relative(1.4))
                    .text_color(name_color(&texts, tk))
                    .when(open, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .children(lines.into_iter().map(|l| {
                        div()
                            .h(line)
                            .flex_none()
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .child(l.clone().test_text(l))
                    }))
                    .into_any_element()
            }
        });
        let row_radius = self.layout.as_ref().map_or(8.0, |lt| lt.row_style.radius);
        let draw_bar = self.tile_bar();
        let tile_radius = if draw_bar { 12.0 } else { row_radius };
        Some(
            // `.tile-item`: the selected edge is an underline, with the
            // bottom corners nearly square; a tab is square and open on
            // its panel's side, with no underline there. Soft Cards and
            // Hairline Ledger clear the bar and use their own ring/radius.
            self.tile_frame(self.row_shell(pos, &texts, selected, tk, cx), tk)
                .border_l(px(0.))
                .rounded(tk.px(tile_radius))
                .when(selected && draw_bar, |d| d.rounded_b(tk.px(2.)))
                // `TileSurface.svelte`: `.tile-item.selected:has(.tile-rename)`
                // sets `border-bottom-color: transparent`, so no stray accent
                // line shows beneath the floating rename box (RN-R2).
                .when(selected && editing, |d| d.border_color(transparent_black()))
                .map(|d| match tab {
                    Some(BandSide::Above) => d.rounded_t(px(0.)),
                    Some(_) => d.rounded_b(px(0.)).border_color(transparent_black()),
                    None => d,
                })
                .relative()
                .child(
                    super::ghost_icon(&texts.path, texts.ghost(), selected)
                        .relative()
                        // With names hidden the icon carries the name as
                        // its tooltip (`title`, #2226).
                        .when(!show_names, |d| {
                            d.gtk_tooltip(SharedString::from(texts.name.clone()))
                        })
                        .test_support()
                        .child(
                            match self
                                .tile_thumbnail(pos, &texts, tk, cx)
                                .or_else(|| self.folder_preview(pos, &texts, tk, cx))
                            {
                                Some(thumb) => thumb,
                                None => entry_icon(
                                    tk,
                                    &texts.icon_name,
                                    texts.is_dir,
                                    texts.is_git,
                                    texts.is_symlink,
                                    self.state.tile_layout.icon(),
                                    cx,
                                )
                                .into_any_element(),
                            },
                        )
                        // `.video-thumbnail-marker`: the video badge 2px
                        // inside the icon square's bottom right, over the
                        // frame or the icon (never on audio's cover art).
                        .when(!texts.is_dir && thumbnails::is_video(&texts.name), |d| {
                            d.child(div().absolute().bottom(tk.px(2.)).right(tk.px(2.)).child(
                                crate::ui::preview::video::indicator(
                                    SharedString::from(format!(
                                        "video-thumbnail-marker-{}",
                                        texts.path
                                    )),
                                    tk.scale,
                                ),
                            ))
                        }),
                )
                .children(label)
                // `.tile-item .git-indicator { position: absolute; top: 4px;
                // right: 6px }` is measured from the padding box, inside the
                // tile's 1px border (GPUI draws none there): 5px and 7px.
                .children(
                    git_chip(&texts, tk)
                        .map(|chip| div().absolute().top(tk.px(5.)).right(tk.px(7.)).child(chip)),
                )
                // `.tile-item .symlink-badge`: top-left, 14px box (the git
                // indicator owns top-right); hidden while renaming.
                .when(texts.is_symlink && !editing, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(tk.px(5.))
                            .left(tk.px(7.))
                            .size(tk.px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(link_badge(&texts, tk)),
                    )
                })
                .children(self.tile_caret(pos, &texts.path, texts.is_dir, tk, cx))
                .into_any_element(),
        )
    }

    /// An image tile's thumbnail in the icon square; `None` draws the file
    /// icon (not an image, still loading, or none could be made).
    fn tile_thumbnail(
        &self,
        pos: usize,
        texts: &RowTexts,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !thumbnails::wants_thumbnail(&texts.name, texts.is_dir) {
            return None;
        }
        self.thumbnail_image(
            pos,
            texts,
            self.state.tile_layout.tile,
            "tile-thumb",
            tk,
            cx,
        )
    }

    /// `.tile-caret`: a round badge on a top-level folder's icon that opens
    /// or closes its panel (carets shown only). It never takes the row press.
    fn tile_caret(
        &self,
        pos: usize,
        path: &str,
        is_dir: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let capability = self.state.capability();
        let depth = self.state.place(pos).map_or(0, |p| p.depth);
        if !is_dir || !self.carets_shown(cx) || !folder_peek::can_peek_at(capability, depth) {
            return None;
        }
        let open = self.state.is_open(path);
        let side = open
            .then(|| {
                self.tile_model_sides()
                    .and_then(|sides| sides.get(path).copied())
            })
            .flatten();
        let accent = tk.c(|t| t.accent);
        let target = path.to_string();
        let icon = match (open, side) {
            (false, _) => IconName::ChevronRight,
            (true, Some(BandSide::Above)) => IconName::ChevronUp,
            (true, _) => IconName::ChevronDown,
        };
        Some(
            div()
                .id(SharedString::from(format!("caret-{path}")))
                .test_support()
                .absolute()
                // `left: calc(50% + icon / 2 - 14px)`: the icon's corner
                // in a tile of any width.
                .left(relative(0.5))
                .ml(tk.px(self.state.tile_layout.icon() / 2.0 - 14.0))
                .top(tk.px(self.state.tile_layout.pad_top + self.state.tile_layout.icon() - 14.0))
                .size(tk.px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(if open {
                    accent
                } else {
                    tk.c(|t| t.control_stroke)
                })
                .bg(tk.c(|t| t.background))
                .text_color(if open {
                    accent
                } else {
                    tk.c(|t| t.text_secondary)
                })
                .cursor_pointer()
                .hover(move |s| s.border_color(accent))
                .child(Icon::new(icon).with_size(tk.px(11.)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.focus.focus(window, cx);
                        cx.emit(super::PaneEvent::Activated);
                        this.toggle_peek(&target, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    /// The sides of the open panels as last laid out.
    fn tile_model_sides(&self) -> Option<&HashMap<String, BandSide>> {
        (self.state.view == ViewMode::Tiles && !self.state.peek.tile_sides.is_empty())
            .then_some(&self.state.peek.tile_sides)
    }

    pub(super) fn render_tiles(&mut self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        if let Some(model) = self.tile_model() {
            // Sides are remembered while their folders stay open (§9.1).
            self.state.peek.tile_sides = model
                .panels
                .iter()
                .map(|(p, s)| (p.clone(), s.side))
                .collect();
            let shown = self.motion_frame(&model, false, cx);
            return self.render_tile_panels(&model, &shown, tk, cx);
        }
        // The last panel closed: its motion still draws the panel layout,
        // ending at the plain grid.
        if self.tile_motion.leaving_panels() {
            let model = self.flat_tile_model();
            let shown = self.motion_frame(&model, true, cx);
            if self.tile_motion.running() {
                return self.render_tile_panels(&model, &shown, tk, cx);
            }
        }
        self.tile_motion.forget_layout();
        let super::reflow::Grid {
            columns,
            creating,
            count,
            rows,
            overflows,
        } = self.tile_grid();
        let tile_width = self.classic_tile_width(overflows);
        let list = uniform_list(
            "tile-rows",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let tk = Tokens::in_window(window, cx);
                let now = AppState::now_ms();
                let moment = cx.background_executor().now();
                range
                    .map(|r| {
                        let start = r * columns;
                        let end = (start + columns).min(count);
                        // Rows `rowHeight` apart (`itemHeight=
                        // {layout.rowHeight}`), each on its own snapped
                        // edges (`item_pitch`, `row_edges`): a rounded
                        // pitch drifted from the peek layout's rows (0.5px
                        // a row at 50%).
                        div()
                            .w_full()
                            // The list's pitched row (`item_pitch`).
                            .h_full()
                            .flex()
                            .gap(tk.px(this.state.tile_layout.gap))
                            .px(tk.px(GRID_X))
                            // `repeat(columns, minmax(0, 1fr))`: tracks
                            // share the row, and a short last row keeps
                            // the same tracks.
                            .children((start..start + columns).map(|at| {
                                let cell = div().flex_1().min_w_0();
                                let tile = match at.checked_sub(creating) {
                                    _ if at >= end => None,
                                    Some(pos) => this.tile(pos, now, tile_width, &tk, cx),
                                    None => Some(this.render_tile_create(&tk, cx)),
                                };
                                // A split's glide (RN-11).
                                let cell = super::reflow::glided(
                                    cell,
                                    this.glide_offset(at, creating, moment),
                                    tk.scale,
                                );
                                match tile {
                                    Some(tile) => cell.child(tile),
                                    None => cell,
                                }
                            }))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .item_pitch(
            px(GRID_TOP * tk.scale),
            px(self.state.tile_layout.row_pitch() * tk.scale),
        )
        .track_scroll(&self.rows_scroll)
        .size_full()
        .when(overflows, |l| l.pr(tk.px(tk.t.scrollbar().gutter)));
        crate::ui::scrollbar::with_vertical(
            div()
                .size_full()
                .relative()
                // The rows' viewport (the list clips its rows there too).
                .overflow_hidden()
                .child(self.scroller_probe())
                .child(list),
            "tiles-vbar",
            &self.rows_scroll,
            tk,
        )
    }

    /// The panel layout, drawn from `shown`: the model's geometry, or a
    /// motion frame (closing panels' ghosts included).
    fn render_tile_panels(
        &mut self,
        model: &TileModel,
        shown: &[tile_panels::GroupGeometry],
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = AppState::now_ms();
        let c = model.metrics.columns.max(1);
        let view = self.design_viewport().1;
        let scroll = self.tiles_scroll_top(false);
        let offsets = tile_panels::group_offsets(shown);
        let total = offsets.last().copied().unwrap_or(0.0);
        let compact = self.tile_motion.running();
        let mut sources = HashMap::new();
        let mut children: Vec<AnyElement> = Vec::new();
        for (g, geometry) in shown.iter().enumerate() {
            let (g0, g1) = (offsets[g], offsets[g + 1]);
            if g1 < scroll - 200.0 || g0 > scroll + view + 200.0 {
                continue;
            }
            let row_y = GRID_TOP + g0 + geometry.row_top;
            let group_top = GRID_TOP + g0;
            // Outlines first, so tiles and panels paint over them.
            for o in tile_outline::group_outlines(geometry, &model.metrics, compact) {
                let live = model.panels.contains_key(&o.path);
                let fade = geometry
                    .boxes
                    .iter()
                    .find(|b| b.path == o.path)
                    .map_or(1.0, |b| b.opacity);
                children.push(outline_element(
                    &o,
                    group_top,
                    self.tile_outline_hot(&o.path),
                    fade,
                    live,
                    tk,
                ));
                // A temporary panel's tab across the band gap belongs to
                // no element: a bridge keeps it inside the peek and takes
                // its drops (`outline-bridge-hit`, `[data-spring-bridge]`).
                if let Some(r) = o
                    .bridge
                    .filter(|_| live && self.state.is_spring_open(&o.path))
                {
                    let el = div()
                        .absolute()
                        .left(tk.px(GRID_X + r.x0))
                        .top(tk.px(group_top + r.y0))
                        .w(tk.px(r.x1 - r.x0))
                        .h(tk.px(r.y1 - r.y0));
                    children.push(
                        self.spring_bridge(el, o.path.clone(), 0.0)
                            .into_any_element(),
                    );
                }
                if let Some(ribbon) = o.ribbon.as_ref().filter(|_| live) {
                    children
                        .push(self.ribbon_element(&o.path, ribbon, geometry, group_top, tk, cx));
                }
            }
            for (i, &entry) in model.top.iter().enumerate().skip(g * c).take(c) {
                let (x0, x1) = tile_panels::cell_x(i % c, &model.metrics);
                let tile = if entry == CREATE_TILE {
                    Some(self.render_tile_create(tk, cx))
                } else {
                    self.tile(entry, now, x1 - x0, tk, cx)
                };
                if let Some(tile) = tile {
                    let (top, height) = row_edges(row_y, self.state.tile_layout.row_pitch(), tk);
                    children.push(
                        div()
                            .absolute()
                            .left(tk.px(GRID_X + x0))
                            .top(top)
                            .w(tk.px(x1 - x0))
                            .h(height)
                            .child(tile)
                            .into_any_element(),
                    );
                }
            }
            for b in &geometry.boxes {
                if model.panels.contains_key(&b.path) {
                    sources.extend(self.ghost_source(model, b, now, cx));
                    children.extend(self.tile_panel(model, b, GRID_TOP + g0, now, tk, cx));
                } else if let Some(ghost) = self.tile_motion.ghosts.get(&b.path) {
                    children.push(self.tile_ghost(model, b, ghost, GRID_TOP + g0, tk, cx));
                }
            }
        }
        self.tile_motion.sources = sources;
        let panels = div()
            .id("tile-panels")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.peek.tiles_scroll)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(tk.px(total + 2.0 * GRID_TOP))
                    .child(self.scroller_probe())
                    .children(children),
            );
        crate::ui::scrollbar::with_vertical(panels, "tiles-vbar", &self.peek.tiles_scroll, tk)
    }

    /// An open folder's panel: its grid of tiles scrolling inside the box,
    /// a stacked panel's label, and "+N more".
    /// The content rows a panel draws at scroll `top`: those visible plus
    /// one past the bottom.
    fn panel_window(b: &PanelBox, top: f32, row_height: f32) -> (usize, usize) {
        let pad_top = tile_panels::panel_pad_top(b.side);
        let first_row = ((top - pad_top) / row_height).floor().max(0.0) as usize;
        let last_row = ((top + b.height) / row_height).ceil().max(0.0) as usize + 1;
        (first_row, last_row)
    }

    /// What `b`'s live panel shows now, for its ghost should it close.
    fn ghost_source(
        &self,
        model: &TileModel,
        b: &PanelBox,
        now: i64,
        cx: &App,
    ) -> Option<(String, TileGhost)> {
        let spec = model.panels.get(&b.path)?;
        let max = (spec.content_height - b.height).max(0.0);
        let top = self.panel_top(&b.path).clamp(0.0, max);
        let cols = spec.cols.max(1);
        let (first_row, last_row) = Self::panel_window(b, top, model.row_height);
        let entries = spec
            .entries
            .iter()
            .skip(first_row * cols)
            .take(last_row.saturating_sub(first_row) * cols)
            .filter_map(|&entry| {
                let t = self.entry_texts(entry, now, cx)?;
                Some(GhostTile {
                    icon_name: t.icon_name,
                    name: t.name,
                    is_dir: t.is_dir,
                    is_git: t.is_git,
                    is_symlink: t.is_symlink,
                })
            })
            .collect();
        Some((
            b.path.clone(),
            TileGhost {
                name: crate::domain::paths::basename(&b.path).to_string(),
                count: spec.entries.len(),
                message: spec.message.clone(),
                cols,
                track: spec.track,
                scroll_top: top,
                first_row,
                entries,
            },
        ))
    }

    /// `TilePanelGhost.svelte`: a closing panel's last content collapsing
    /// with the motion frame. Inert: no entry, drop target, press handler
    /// or test text, so nothing live reaches it; the wrapper's id is its
    /// only handle, for tests.
    fn tile_ghost(
        &self,
        model: &TileModel,
        b: &PanelBox,
        ghost: &TileGhost,
        group_top: f32,
        tk: &Tokens,
        cx: &App,
    ) -> AnyElement {
        let layout = &self.state.tile_layout;
        let pad_top = tile_panels::panel_pad_top(b.side);
        let cols = ghost.cols.max(1);
        let inset =
            ((b.width - tile_panels::PANEL_PAD_X - cols as f32 * ghost.track) / 2.0).max(0.0);
        let tile_width = ghost.track - layout.gap;
        let label_width = tile_width * tk.scale - 2.0 * layout.inset_x_device(tk.scale);
        let tiles = ghost.entries.iter().enumerate().map(|(i, t)| {
            let (row, col) = (ghost.first_row + i / cols, i % cols);
            let lines = label_lines(&t.name, label_width, tk, false, cx);
            div()
                .absolute()
                .left(tk.px(PANEL_PAD_NEAR + inset + col as f32 * ghost.track + layout.gap / 2.0))
                .top(tk.px(pad_top + row as f32 * model.row_height - ghost.scroll_top))
                .w(tk.px(tile_width))
                .h(tk.px(layout.height))
                .flex()
                .flex_col()
                .items_center()
                .pt(tk.px(layout.pad_top + thumbnails::TILE_TOP_EDGE))
                .px(px(layout.inset_x_device(tk.scale)))
                .gap(tk.px(thumbnails::TILE_ICON_GAP))
                .child(entry_icon(
                    tk,
                    &t.icon_name,
                    t.is_dir,
                    t.is_git,
                    t.is_symlink,
                    layout.icon(),
                    cx,
                ))
                .children(layout.show_names.then(|| {
                    div()
                        .pt(tk.px(thumbnails::TILE_NAME_PAD_TOP))
                        .flex()
                        .flex_col()
                        .items_center()
                        .text_size(tk.text_px(13.))
                        .line_height(relative(1.4))
                        .text_color(tk.c(|th| th.text_primary))
                        .children(lines.into_iter().map(|l| {
                            div()
                                .h(px(thumbnails::TILE_NAME_LINE * tk.scale))
                                .flex_none()
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .child(l)
                        }))
                }))
        });
        let message = ghost
            .message
            .clone()
            .filter(|_| ghost.entries.is_empty())
            .map(|m| {
                div()
                    .absolute()
                    .left(tk.px(PANEL_PAD_NEAR))
                    .right(tk.px(PANEL_PAD_NEAR))
                    .top(tk.px(pad_top - ghost.scroll_top))
                    .h(tk.px(model.row_height))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(tk.text_px(12.))
                    .text_color(tk.c(|th| th.text_secondary))
                    .child(m)
            });
        let label = b.label.map(|(x0, width)| {
            div()
                .absolute()
                .left(tk.px(x0 - b.x0))
                .top(tk.px(-b.label_height))
                .w(tk.px(width))
                .h(tk.px(b.label_height.max(0.0)))
                .flex()
                .items_center()
                .gap(tk.px(7.))
                .pl(tk.px(14.))
                .pr(tk.px(8.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(tk.text_px(13.))
                .child(entry_icon(tk, &ghost.name, true, false, false, 16., cx))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(ghost.name.clone()),
                )
                .child(
                    div()
                        .text_color(tk.c(|th| th.text_secondary))
                        .child(format!(
                            "· {} {}",
                            ghost.count,
                            if ghost.count == 1 { "item" } else { "items" }
                        )),
                )
        });
        div()
            .id(SharedString::from(format!("tile-panel-ghost-{}", b.path)))
            .test_support()
            .absolute()
            .left(tk.px(GRID_X + b.x0))
            .top(tk.px(group_top + b.top))
            .w(tk.px(b.width))
            .h(tk.px(b.height.max(0.0)))
            .opacity(b.opacity.clamp(0.0, 1.0))
            .children(label)
            .child(
                div()
                    .absolute()
                    .size_full()
                    .rounded(px(tile_panels::R_PANEL))
                    .overflow_hidden()
                    .children(message)
                    .children(tiles),
            )
            .into_any_element()
    }

    fn tile_panel(
        &self,
        model: &TileModel,
        b: &PanelBox,
        group_top: f32,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let path = b.path.as_str();
        let Some(spec) = model.panels.get(path) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let max = (spec.content_height - b.height).max(0.0);
        let top = self.panel_top(path).clamp(0.0, max);
        let pad_top = tile_panels::panel_pad_top(b.side);
        let inset = TileModel::panel_inset(spec, b);
        let cols = spec.cols.max(1);
        let row_height = model.row_height;
        let (first_row, last_row) = Self::panel_window(b, top, row_height);
        let tiles = spec
            .entries
            .iter()
            .enumerate()
            .skip(first_row * cols)
            .take((last_row.saturating_sub(first_row)) * cols)
            .filter_map(|(offset, &entry)| {
                let (row, col) = (offset / cols, offset % cols);
                let tile =
                    self.tile(entry, now, spec.track - self.state.tile_layout.gap, tk, cx)?;
                Some(
                    div()
                        .absolute()
                        .left(tk.px(PANEL_PAD_NEAR
                            + inset
                            + col as f32 * spec.track
                            + self.state.tile_layout.gap / 2.0))
                        .top(tk.px(pad_top + row as f32 * row_height - top))
                        .w(tk.px(spec.track - self.state.tile_layout.gap))
                        .h(tk.px(self.state.tile_layout.height))
                        .child(tile)
                        .into_any_element(),
                )
            })
            .collect::<Vec<_>>();
        let message = spec
            .message
            .clone()
            .filter(|_| spec.entries.is_empty())
            .map(|m| {
                crate::ui::a11y_probe::probe(
                    div()
                        .id(SharedString::from(format!("tile-panel-state-{path}")))
                        // `TilePanel.svelte`'s `role="status"`.
                        .role(Role::Status)
                        .aria_label(m.clone())
                        .absolute()
                        .left(tk.px(PANEL_PAD_NEAR))
                        .right(tk.px(PANEL_PAD_NEAR))
                        .top(tk.px(pad_top))
                        .h(tk.px(row_height))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(tk.text_px(12.))
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(m.clone().test_text(m)),
                )
            });
        // `TilePanel.svelte`'s mask: an edge with tiles scrolled past it
        // fades out. GPUI has no alpha mask, so the panel's surface fades
        // in over the tiles instead (as the List card does).
        let (fade_top, fade_bottom) = tile_panels::panel_fades(spec.content_height, b.height, top);
        // The panel's surface is `pressed` over the pane (its outline's
        // fill).
        let surface = tk.c(|t| t.pressed.over(t.background));
        let fade = |edge: &str, bottom: bool| {
            div()
                .id(SharedString::from(format!("tile-panel-fade-{edge}-{path}")))
                .absolute()
                .left_0()
                .right_0()
                .h(tk.px(crate::domain::list_flow::CARD_FADE))
                .when(bottom, |d| d.bottom_0())
                .when(!bottom, |d| d.top_0())
                .bg(linear_gradient(
                    if bottom { 180. } else { 0. },
                    linear_color_stop(surface.opacity(0.), 0.),
                    linear_color_stop(surface, 1.),
                ))
                .test_support()
        };
        let fades = [
            fade_top.then(|| fade("top", false)),
            fade_bottom.then(|| fade("bottom", true)),
        ];
        let target = path.to_string();
        let scroll_path = path.to_string();
        let panel = div()
            .id(SharedString::from(format!("tile-panel-{path}")))
            .test_support()
            .absolute()
            .left(tk.px(GRID_X + b.x0))
            .top(tk.px(group_top + b.top))
            .w(tk.px(b.width))
            .h(tk.px(b.height))
            .rounded(px(tile_panels::R_PANEL))
            .when(b.opacity < 1.0, |d| d.opacity(b.opacity.clamp(0.0, 1.0)))
            // The surface is its outline's, painted under the row.
            .overflow_hidden()
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, w, cx| {
                // This wheel stops the event, so it releases a keyboard
                // reveal's hold on the scroll here.
                this.release_reveal();
                let scale = Tokens::get(cx).scale;
                let dy = -f32::from(e.delta.pixel_delta(w.line_height()).y) / scale;
                let current = this.panel_top(&scroll_path).clamp(0.0, max);
                // Scrolls inside until its end, then the grid scrolls.
                let consumes = dy != 0.0
                    && if dy < 0.0 {
                        current > 0.5
                    } else {
                        max - current > 0.5
                    };
                if consumes {
                    this.peek
                        .panel_scroll
                        .insert(scroll_path.clone(), (current + dy).clamp(0.0, max));
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .children(message)
            .children(tiles)
            .children(fades.into_iter().flatten());
        // A press in the panel between tiles is not the grid's background.
        let panel = self.claim_press(panel, cx);
        out.push(self.drop_into(panel, target, cx).into_any_element());
        if let Some((x0, width)) = b.label {
            out.push(self.stacked_label(spec, b, x0, width, group_top + b.top, tk, cx));
        }
        out.extend(self.tile_grip(model, path, b, group_top, tk, cx));
        let more = model.panel_more_count(path, top);
        if more > 0 {
            let y = if b.side == BandSide::Above {
                group_top + b.top - 7.0
            } else {
                group_top + b.top + b.height - 7.0
            };
            let label = format!("+{more} more");
            out.push(
                div()
                    .absolute()
                    .left(tk.px(GRID_X + b.x0 + b.width / 2.0 + 30.0))
                    .top(tk.px(y))
                    .h(tk.px(14.))
                    .text_size(tk.text_px(10.))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .when(b.opacity < 1.0, |d| d.opacity(b.opacity.clamp(0.0, 1.0)))
                    .child(label.clone().test_text(label))
                    .into_any_element(),
            );
        }
        out
    }

    /// `TilePanelGrip.svelte`: a 52x14 handle straddling the panel's far
    /// edge (the bottom below its row, the top above it), drawing a 38x4
    /// pill in `--text-tertiary` at 35% (70% hovered). Dragging it sets
    /// the preferred height of every panel in the band, clamped
    /// (`clampPreferredHeight`), so the band follows the pointer.
    fn tile_grip(
        &self,
        model: &TileModel,
        path: &str,
        b: &tile_panels::PanelBox,
        group_top: f32,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // A temporary panel has no height of its own to remember.
        if self.state.is_spring_open(path) {
            return None;
        }
        let range = model.grip_range(path)?;
        let edge = if b.side == BandSide::Above {
            group_top + b.top
        } else {
            group_top + b.top + b.height
        };
        let members: Vec<String> = model
            .band_members(path)
            .into_iter()
            .map(str::to_string)
            .collect();
        let bounds = model.bounds;
        let payload = TileGrip {
            path: path.to_string(),
        };
        let own = path.to_string();
        let focus = self.peek.grip_focus(path, cx);
        let key_members = members.clone();
        let key_own = own.clone();
        let row_height = model.row_height;
        Some(
            div()
                .id(SharedString::from(format!("tile-panel-grip-{path}")))
                .test_support()
                .track_focus(&focus)
                .role(Role::Splitter)
                .aria_label(format!("Resize {}", crate::domain::paths::basename(path)))
                .aria_orientation(Orientation::Horizontal)
                .aria_numeric_value(range.height.round() as f64)
                .aria_min_numeric_value(bounds.0 as f64)
                .aria_max_numeric_value(bounds.1.min(range.content) as f64)
                .absolute()
                .left(tk.px(GRID_X + b.x0 + b.width / 2.0 - 26.0))
                .top(tk.px(edge - 7.0))
                .w(tk.px(52.))
                .h(tk.px(14.))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::ResizeUpDown)
                .when(b.opacity < 1.0, |d| d.opacity(b.opacity.clamp(0.0, 1.0)))
                .group("tile-grip")
                .child(
                    div()
                        .id(SharedString::from(format!("tile-panel-grip-pill-{path}")))
                        .test_support()
                        .w(tk.px(38.))
                        .h(tk.px(4.))
                        .rounded(tk.px(2.))
                        .bg(tk.c(|t| t.text_tertiary.mix_transparent(35.0)))
                        .group_hover("tile-grip", |s| {
                            s.bg(tk.c(|t| t.text_tertiary.mix_transparent(70.0)))
                        }),
                )
                // Never a tile press, a marquee or a file drag, and focus
                // stays where it was.
                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation()
                })
                // Separator keys (PS-39a, `gripKeyHeight`): an arrow moves
                // the far edge one tile row, Home/End the bounds.
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                    let m = &e.keystroke.modifiers;
                    if m.control || m.alt || m.shift || m.platform {
                        return;
                    }
                    let Some(key) = GripKey::from_key(&e.keystroke.key) else {
                        return;
                    };
                    cx.stop_propagation();
                    let height = range.after_key(key, row_height, bounds);
                    if (height - range.height).abs() >= 0.5 {
                        // The band's row stays in place, at once.
                        this.tile_motion.hold = Some(key_own.clone());
                        for m in &key_members {
                            this.state.peek.tile_heights.insert(m.clone(), height);
                        }
                        cx.notify();
                    }
                }))
                .on_drag(payload, |_, _, _, cx| cx.new(|_| super::EmptyDrag))
                .on_drag_move::<TileGrip>(cx.listener(
                    move |this, e: &DragMoveEvent<TileGrip>, _, cx| {
                        if e.drag(cx).path != own {
                            return;
                        }
                        let scale = Tokens::get(cx).scale.max(0.01);
                        // The grip sits on this frame's edge: the pointer's
                        // distance from its centre is how far the edge moves
                        // from this frame's height.
                        let dy = f32::from(e.event.position.y - e.bounds.center().y) / scale;
                        let height = range.drag(dy, bounds);
                        let changed = members
                            .iter()
                            .any(|m| this.state.peek.tile_heights.get(m).copied() != Some(height));
                        if changed && (height - range.height).abs() >= 0.5 {
                            this.tile_motion.hold = Some(own.clone());
                            for m in &members {
                                this.state.peek.tile_heights.insert(m.clone(), height);
                            }
                            cx.notify();
                        }
                    },
                ))
                .into_any_element(),
        )
    }

    /// `.tile-panel-label`: a stacked panel names its folder, with Close.
    #[allow(clippy::too_many_arguments)]
    fn stacked_label(
        &self,
        spec: &tile_panels::PanelSpec,
        b: &PanelBox,
        x0: f32,
        width: f32,
        panel_top: f32,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = crate::domain::paths::basename(&spec.path).to_string();
        // `<FileIcon entry={folder}>`: the folder's own icon (a repo's,
        // a link's), read from its row.
        let (is_git, is_symlink) = self
            .state
            .position_of(&spec.path)
            .and_then(|pos| self.state.row(pos))
            .map_or((false, false), |row| (row.is_git_repo(), row.is_symlink()));
        let count = spec.entries.len();
        let close = spec.path.clone();
        let hover = tk.c(|t| t.pressed);
        let label = div()
            .id(SharedString::from(format!(
                "tile-panel-label-{}",
                spec.path
            )))
            .test_support()
            .absolute()
            .left(tk.px(GRID_X + x0))
            // Its tab rises `label_height` (less mid-motion).
            .top(tk.px(panel_top - b.label_height))
            .w(tk.px(width))
            .h(tk.px(b.label_height.max(0.0)))
            .when(b.opacity < 1.0, |d| d.opacity(b.opacity.clamp(0.0, 1.0)))
            .flex()
            .items_center()
            .gap(tk.px(7.))
            .pl(tk.px(14.))
            .pr(tk.px(8.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(tk.text_px(13.))
            .child(entry_icon(tk, &name, true, is_git, is_symlink, 16., cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
            .child(div().text_color(tk.c(|t| t.text_secondary)).child(format!(
                "· {count} {}",
                if count == 1 { "item" } else { "items" }
            )))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "tile-panel-close-{}",
                        spec.path
                    )))
                    .test_support()
                    .ml_auto()
                    .size(tk.px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .text_color(tk.c(|t| t.text_secondary))
                    .hover(move |s| s.bg(hover))
                    .cursor_pointer()
                    .child(
                        gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Close)
                            .with_size(tk.px(10.)),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_peek(&close, cx))),
            );
        // The label is part of its panel (`TilePanel.svelte`): a drop on
        // it lands in the folder, and under a drag it is inside the peek.
        self.drop_into(label, spec.path.clone(), cx)
            .into_any_element()
    }

    /// Whether `path`'s outline is emphasized: its tile or a tile in its
    /// panel is hovered, or its ribbon is (#503: immediate).
    pub fn tile_outline_hot(&self, path: &str) -> bool {
        self.peek.ribbon_hot.as_deref() == Some(path)
            || self
                .peek
                .hovered
                .as_deref()
                .is_some_and(|h| crate::domain::paths::is_within(h, path))
    }

    /// A stacked panel's ribbon as input: hovering its 14px stroke
    /// emphasizes the outline (`.outline-ribbon-hit`), and while the panel
    /// is a drag's temporary peek the channel 32px either side of it, where
    /// no tile, panel or label covers it, is inside the peek and takes its
    /// drops (`.outline-channel-hit`, `[data-spring-bridge]`). The element
    /// spans the ribbon, for tests.
    fn ribbon_element(
        &self,
        path: &str,
        ribbon: &tile_outline::Ribbon,
        geometry: &tile_panels::GroupGeometry,
        group_top: f32,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let centre = &ribbon.geometry.centre;
        let half = tile_panels::RIBBON_HALF;
        let (x0, x1, y0, y1) = centre.iter().fold(
            (
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
            ),
            |(a, b, c, d), q| (a.min(q.x), b.max(q.x), c.min(q.y), d.max(q.y)),
        );
        let (x0, x1) = (x0 - half, x1 + half);
        let scale = tk.scale;
        let hit = ribbon.geometry.clone();
        let owner = path.to_string();
        let weak = cx.entity().downgrade();
        let el = div()
            .id(SharedString::from(format!("tile-ribbon-{path}")))
            .test_support()
            .absolute()
            .left(tk.px(GRID_X + x0))
            .top(tk.px(group_top + y0))
            .w(tk.px(x1 - x0))
            .h(tk.px((y1 - y0).max(0.0)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let mask = window.content_mask().bounds;
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble {
                                return;
                            }
                            let local = e.position - bounds.origin;
                            let (x, y) = (
                                f32::from(local.x) / scale + x0,
                                f32::from(local.y) / scale + y0,
                            );
                            let over = mask.contains(&e.position)
                                && tile_outline::ribbon_hit(&hit, x, y, RIBBON_HIT_HALF);
                            let owner = owner.clone();
                            let _ = weak.update(cx, |this, cx| {
                                let hot = this.peek.ribbon_hot.as_deref() == Some(owner.as_str());
                                if over && !hot && !this.marquee_active() {
                                    this.peek.ribbon_hot = Some(owner);
                                    cx.notify();
                                } else if !over && hot {
                                    this.peek.ribbon_hot = None;
                                    cx.notify();
                                }
                            });
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        if !self.state.is_spring_open(path) {
            return el.into_any_element();
        }
        // The tiles, panels and labels sit over the channel; the parent
        // tile and the panel's own label are the peek's anyway.
        let mut covered: Vec<tile_panels::Rect> = geometry
            .boxes
            .iter()
            .filter(|b| b.path != path)
            .flat_map(tile_outline::panel_rects)
            .collect();
        covered.push(tile_panels::Rect {
            x0: f32::NEG_INFINITY,
            x1: f32::INFINITY,
            y0: geometry.row_top,
            y1: ribbon.route.sy,
        });
        let rects = tile_outline::ribbon_corridor(&ribbon.geometry, RIBBON_CHANNEL_HALF, &covered)
            .into_iter()
            .map(|r| (r.x0 - x0, r.y0 - y0, r.x1 - x0, r.y1 - y0))
            .collect();
        self.spring_bridge_rects(el, path.to_string(), rects, scale)
            .into_any_element()
    }
}

/// Half the ribbon's hover stroke (`.outline-ribbon-hit`, 14px).
const RIBBON_HIT_HALF: f32 = 7.0;
/// Half the channel's stroke (`.outline-channel-hit`, 64px).
const RIBBON_CHANNEL_HALF: f32 = 32.0;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Sizable as _;

/// A panel's tab-and-page outline (#1241, spec §9.3–§9.4,
/// `TilePanelOutlines.svelte`): the contour's fill, a 1px hairline, and a
/// 1.5px accent that is solid round the tab (a stacked panel's parent
/// highlight and label) and fades into the hairline (along the ribbon, and
/// down the panel). Quiet at 78% unless emphasized. Decorative: it takes
/// no input. The wrapper spans the contour, for tests.
/// Mid-motion it fades with its panel (`fade`); a closing panel's outline
/// (not `live`) has an id of its own.
fn outline_element(
    o: &PanelOutline,
    group_top: f32,
    hot: bool,
    fade: f32,
    live: bool,
    tk: &Tokens,
) -> AnyElement {
    let outline = o.outline.clone();
    let (x0, top, bottom) = (outline.x0, outline.top, outline.bottom);
    let scale = tk.scale;
    let fill = tk.c(|t| t.pressed);
    let hair = tk.c(|t| t.surface_stroke);
    let accent = tk.c(|t| t.accent);
    let opacity = if hot { 1.0 } else { 0.78 } * fade.clamp(0.0, 1.0);
    let id = if live {
        format!("tile-outline-{}", o.path)
    } else {
        format!("tile-outline-ghost-{}", o.path)
    };
    div()
        .id(SharedString::from(id))
        .test_support()
        .absolute()
        .left(tk.px(GRID_X + x0))
        .top(tk.px(group_top + top))
        .w(tk.px(outline.x1 - x0))
        .h(tk.px(bottom - top))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    // Contour coordinates are group-local; the wrapper sits
                    // at (x0, top) of them.
                    let at = |(x, y): (f32, f32)| {
                        bounds.origin + point(px((x - x0) * scale), px((y - top) * scale))
                    };
                    let build = |mut builder: PathBuilder| {
                        for seg in &outline.path {
                            match *seg {
                                Seg::Move(x, y) => builder.move_to(at((x, y))),
                                Seg::Line(x, y) => builder.line_to(at((x, y))),
                                Seg::Arc { r, sweep, to } => builder.arc_to(
                                    point(px(r * scale), px(r * scale)),
                                    px(0.),
                                    false,
                                    sweep,
                                    at(to),
                                ),
                                Seg::Quad { ctrl, to } => builder.curve_to(at(to), at(ctrl)),
                                Seg::Cubic { c1, c2, to } => {
                                    builder.cubic_bezier_to(at(to), at(c1), at(c2))
                                }
                                Seg::Close => builder.close(),
                            }
                        }
                        builder.build().ok()
                    };
                    if let Some(p) = build(PathBuilder::fill()) {
                        window.paint_path(p, fill.opacity(opacity));
                    }
                    if let Some(p) = build(PathBuilder::stroke(px(scale))) {
                        window.paint_path(p, hair.opacity(opacity));
                    }
                    // GPUI's gradients take two stops: the accent is painted
                    // band by band between its stops, each band masked to
                    // its rows. A gradient runs over the stroke's bounds
                    // (the contour plus half the line).
                    let half = 0.75;
                    let span = (bottom - top + 2.0 * half).max(1.0);
                    let frac = |y: f32| (y - top + half) / span;
                    let solid = accent.opacity(opacity);
                    let mut bands = Vec::with_capacity(outline.accent.len() + 1);
                    if let (Some(first), Some(last)) =
                        (outline.accent.first(), outline.accent.last())
                    {
                        bands.push((top - 2.0, first.opacity, first.y, first.opacity));
                        bands.extend(
                            outline
                                .accent
                                .windows(2)
                                .map(|w| (w[0].y, w[0].opacity, w[1].y, w[1].opacity)),
                        );
                        bands.push((last.y, last.opacity, bottom + 2.0, last.opacity));
                    }
                    for (ya, oa, yb, ob) in bands {
                        if (oa <= 0.0 && ob <= 0.0) || yb <= ya {
                            continue;
                        }
                        let mask = Bounds::from_corners(
                            point(bounds.left() - px(4. * scale), at((x0, ya)).y),
                            point(bounds.right() + px(4. * scale), at((x0, yb)).y),
                        );
                        let gradient = linear_gradient(
                            180.,
                            linear_color_stop(solid.opacity(oa), frac(ya)),
                            linear_color_stop(solid.opacity(ob), frac(yb)),
                        );
                        if let Some(p) = build(PathBuilder::stroke(px(1.5 * scale))) {
                            window.with_content_mask(Some(ContentMask { bounds: mask }), |w| {
                                w.paint_path(p, gradient)
                            });
                        }
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// A name, label width bits, font size bits and weight.
type LabelKey = (String, u32, u32, bool);

thread_local! {
    /// Laid-out names by (name, width, bold): measuring shapes text, and
    /// every visible tile asks each frame. Cleared when it grows large.
    static LABEL_LINES: std::cell::RefCell<HashMap<LabelKey, Vec<String>>> =
        std::cell::RefCell::default();
}

/// A tile name's lines in a label `width` device px wide, shaped as the
/// label paints them: the UI font at 13px (semibold for an open folder) in
/// the body's letter spacing.
fn label_lines(name: &str, width: f32, tk: &Tokens, bold: bool, cx: &App) -> Vec<String> {
    let size = tk.text_px(13.);
    let spacing = tk.body_tracking();
    let key = (
        name.to_string(),
        width.to_bits(),
        f32::from(size).to_bits(),
        bold,
    );
    if let Some(hit) = LABEL_LINES.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let system = WindowTextSystem::new(cx.text_system().clone());
    let mut face = font(crate::ui::theme::ui_font_family(cx));
    if bold {
        face.weight = FontWeight::SEMIBOLD;
    }
    let measure = |text: &str| -> f32 {
        let run = TextRun {
            len: text.len(),
            font: face.clone(),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        f32::from(
            system
                .layout_line_with_spacing(text, size, &[run], None, spacing)
                .width,
        )
    };
    let lines = tile_label::lay_out(name, width, 2, &measure);
    LABEL_LINES.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 4096 {
            c.clear();
        }
        c.insert(key, lines.clone());
    });
    lines
}
