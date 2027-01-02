//! The Tiles view. With Folder Peek panels open (#1241) the grid is laid
//! out by `domain::tile_panels`: each open folder's contents sit in a panel
//! in a band below or above its row, or stacked under it, joined to the
//! folder's tile by a tab (a stacked panel's label by a ribbon). Without
//! panels the grid is a plain uniform list.

use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::peek::scroll_fades;
use super::spring::Zone;
use super::{entry_icon, git_chip, link_badge, name_color, InlineEdit, PaneView, RowTexts};
use crate::domain::distinct_name;
use crate::domain::entry_lineage::row_shows_peek_toggle;
use crate::domain::folder_peek::{self, PeekRow};
use crate::domain::list_flow;
use crate::domain::navigation::{FocusMove, NavKey, NavModifiers, NavOutcome, ViewMode};
use crate::domain::selection::SelectionChange;
use crate::domain::thumbnails;
use crate::domain::tile_label;
use crate::domain::tile_outline::{self, PanelOutline, Seg};
use crate::domain::tile_panels::{
    self, Arrow, BandSide, EntryLocation, PanelBox, PanelSource, TileInput, TileKey, TileModel,
    PANEL_PAD_NEAR,
};
use crate::ui::app_state::AppState;
use crate::ui::bevel;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;

/// The grid's side padding.
pub(super) const GRID_X: f32 = 8.0;
/// The create tile's place in the panels model's top-level order: no entry
/// has this index.
const CREATE_TILE: usize = usize::MAX;
/// The grid's top (and bottom) padding: the scroller's `viewportPadding="8px"`
/// (`TilesView.svelte:91`, `TilePanelsView.svelte:191`). It was 6px, which
/// drew the grid about 3 device px high at 140% (PX-T1).
pub(super) const GRID_TOP: f32 = tile_panels::GRID_PAD;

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

/// A row-major grid as its renderer lays it out (the plain Tiles grid,
/// the List with Folder Peek off).
#[derive(Clone, Copy)]
pub(super) struct Grid {
    pub columns: usize,
    /// 1 while the create row takes the first cell, else 0.
    pub creating: usize,
    /// Cells, the create row's included.
    pub count: usize,
    pub rows: usize,
    /// Whether the rows overflow the list, so the scrollbar's gutter
    /// comes out of them (`overflow: auto`).
    pub overflows: bool,
}

impl Grid {
    /// The entry in row `r`'s `column` (`Some(None)` for the create row's
    /// cell), or None past the last one.
    fn at(self, r: usize, column: usize) -> Option<Option<usize>> {
        let at = r * self.columns + column;
        (at < self.count).then(|| at.checked_sub(self.creating))
    }

    /// Row `r`'s cells, equal shares of it: `draw` fills each from its
    /// column and entry (`None` for the create row's), and a short last row
    /// keeps the same tracks.
    pub fn cells(
        self,
        r: usize,
        mut draw: impl FnMut(usize, Option<usize>) -> Option<AnyElement>,
    ) -> Vec<Div> {
        (0..self.columns)
            .map(|column| {
                let item = self.at(r, column).and_then(|pos| draw(column, pos));
                div().flex_1().min_w_0().children(item)
            })
            .collect()
    }
}

impl PaneView {
    /// The panel layout while peeks are open in Tiles.
    pub(super) fn tile_model(&self) -> Option<TileModel> {
        if self.state.drawn_view() != ViewMode::Tiles {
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

    /// The plain grid laid out as panels without any, as the anchor
    /// compares it with the panel layout (`tile_anchor`).
    pub(super) fn flat_tile_model(&self) -> TileModel {
        let create = self.is_creating().then_some(CREATE_TILE);
        self.build_tile_model(create.into_iter().chain(0..self.state.len()).collect(), &[])
    }

    fn build_tile_model(&self, top: Vec<usize>, sources: &[PanelSource]) -> TileModel {
        let columns = self.tile_columns();
        let rows = top.len().div_ceil(columns.max(1));
        tile_panels::build_model(
            top,
            sources,
            TileInput {
                columns,
                width: self.tile_row_width(rows),
                gap: self.state.tile_layout.gap,
                tile_height: self.state.tile_layout.height,
                viewport_height: self.design_viewport().1,
            },
            &self.state.peek.tile_sides,
            &self.state.peek.tile_heights,
        )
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
        let view = self.clear_height();
        let zoom = self.zoom.max(0.01);
        let current = self.tiles_scroll_top(false);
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

    /// [`Grid`] of this listing in `columns`, `overflows` telling from a
    /// row count whether it overflows.
    pub(super) fn grid(&self, columns: usize, overflows: impl FnOnce(usize) -> bool) -> Grid {
        let columns = columns.max(1);
        let creating = usize::from(self.is_creating());
        let count = self.state.len() + creating;
        let rows = count.div_ceil(columns);
        Grid {
            columns,
            creating,
            count,
            rows,
            overflows: overflows(rows),
        }
    }

    fn tile_grid(&self) -> Grid {
        self.grid(self.tile_columns(), |rows| self.grid_overflows(rows))
    }

    /// Whether the plain grid's `rows` overflow the list, so the
    /// scrollbar's gutter comes out of the row (`overflow: auto`). Worked
    /// out from the listing and the list's size, as the panels' model is:
    /// read from the extent the last frame painted, a new folder's first
    /// frame kept the old folder's gutter until something else redrew
    /// (USER-5).
    fn grid_overflows(&self, rows: usize) -> bool {
        2.0 * GRID_TOP + rows as f32 * self.state.tile_layout.row_pitch() > self.clear_height()
    }

    /// The width a grid of `rows` lays its columns out in: the list inside
    /// the grid's padding, less the scrollbar's gutter once the rows alone
    /// overflow. Panels do not count, or opening one would move every column
    /// (#2508): the bar they bring stands in the padding, and what a wider
    /// one (3D edges) needs beyond it is always kept clear.
    fn tile_row_width(&self, rows: usize) -> f32 {
        let gutter = if self.grid_overflows(rows) {
            self.gutter
        } else {
            (self.gutter - GRID_X).max(0.0)
        };
        self.design_viewport().0 - 2.0 * GRID_X - gutter
    }

    /// A `.tile-item`'s box, shared by the real tiles and the create tile:
    /// a centred column, the size's paddings and side inset, and the
    /// icon-to-name gap (#2261: uniform 1px border).
    pub(super) fn tile_frame<E: Styled>(&self, el: E, tk: &Tokens) -> E {
        let layout = self.state.tile_layout;
        el.flex()
            .flex_none()
            .h(relative(layout.box_height() / layout.row_pitch().max(1.0)))
            .flex_col()
            .items_center()
            .pt(tk.px(layout.pad_top))
            .pb(tk.px(layout.pad_bottom))
            .px(px((layout.inset_x - 1.0) * tk.scale))
            .gap(tk.px(thumbnails::TILE_ICON_GAP))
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
    pub(super) fn render_tile_create(&self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let icon_size = self.state.tile_layout.icon();
        let (icon, error) = self.create_parts(icon_size, tk, cx);
        let (spacer_icon, _) = self.create_parts(icon_size, tk, cx);
        let spacer = self
            .tile_frame(div(), tk)
            .border_1()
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
            .border_1()
            .border_color(transparent_black())
            .rounded(tk.radius(12.))
            .cursor_pointer()
            .hover(|d| d.bg(tk.c(|t| t.hover)))
            .child(icon)
            .child(div().w_full().child(self.editor_anchor(tk)))
            .children(error.map(|e| Self::create_error(e, tk)));
        div()
            .relative()
            .w_full()
            .child(spacer)
            .child(tile)
            .into_any_element()
    }

    /// One tile: icon, two-line name and Git chip, with its row gestures.
    pub(super) fn tile(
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
        let tk = &self.entry_tokens(tk, selected, editing);
        let open = self.state.is_open(&texts.path);
        // An open folder's tile is its panel's tab (spec §9.3).
        let tab = self
            .tile_model_sides()
            .and_then(|sides| sides.get(&texts.path))
            .copied();
        // Without names (#2226) a tile is its icon block alone.
        let show_names = self.state.tile_layout.show_names;
        let sel_ink = selected
            .then(|| {
                self.layout
                    .as_ref()
                    .and_then(|lt| lt.row_style.other_selected.fg)
            })
            .flatten();
        let label: Option<AnyElement> = show_names.then(|| {
            if editing {
                // The name's own block stays (the tile keeps its height); the
                // box floats over it (A:181).
                self.editor_anchor(tk)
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
                let (shown, diff_at) = texts.shown_name();
                let lines = label_lines(shown, diff_at, width, tk, open, cx);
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
                    .text_color(name_color(&texts, selected, sel_ink, tk))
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
        let tile_radius = if row_radius == 8.0 { 12.0 } else { row_radius };
        let caret = self.tile_caret(pos, &texts.path, texts.is_dir, tk, cx);
        let has_caret = caret.is_some();
        Some(
            // `.tile-item` (#2261): uniform 1px border, soft fill when
            // selected; an open folder's tab is square on its panel's side.
            self.tile_frame(self.row_shell(pos, &texts, selected, tk, cx), tk)
                .rounded(tk.radius(tile_radius))
                .map(|d| match tab {
                    Some(BandSide::Above) => d.rounded_t(px(0.)),
                    Some(_) => d.rounded_b(px(0.)),
                    None => d,
                })
                .relative()
                // By tile: one file can be listed under several parents.
                .when_some(texts.label_tooltip().filter(|_| !editing), |d, tip| {
                    let whole = div().id(("tile-label", pos)).absolute().inset_0();
                    d.child(whole.gtk_tooltip(tip))
                })
                .child(
                    super::ghost_icon(&texts.path, texts.ghost(), selected)
                        .relative()
                        // With names hidden the icon carries the name as
                        // its tooltip (`title`, #2226).
                        .when(!show_names && texts.label.is_none(), |d| {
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
                        // inside the icon square's bottom right (left, clear
                        // of a caret), over the frame or the icon (never on
                        // audio's cover art).
                        .when(!texts.is_dir && thumbnails::is_video(&texts.name), |d| {
                            let at = div().absolute().bottom(tk.px(2.));
                            let at = if has_caret {
                                at.left(tk.px(2.))
                            } else {
                                at.right(tk.px(2.))
                            };
                            d.child(at.child(crate::ui::preview::video::indicator(
                                SharedString::from(format!(
                                    "video-thumbnail-marker-{}",
                                    texts.path
                                )),
                                tk.scale,
                            )))
                        }),
                )
                .children(label)
                // `.tile-item .git-indicator { position: absolute; top: 4px;
                // right: 6px }` inside the tile's 1px border.
                .children(
                    git_chip(&texts, selected, sel_ink, tk)
                        .map(|chip| div().absolute().top(tk.px(4.)).right(tk.px(6.)).child(chip)),
                )
                // `.tile-item .symlink-badge`: top-left, 14px box (the git
                // indicator owns top-right); hidden while renaming.
                .when(texts.is_symlink && !editing, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(tk.px(4.))
                            .left(tk.px(6.))
                            .size(tk.px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(link_badge(&texts, tk)),
                    )
                })
                .children(caret)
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

    /// `.tile-caret`: a round badge on the icon of a top-level folder, or of a
    /// file with edits grouped under it, that opens or closes its panel. With
    /// carets off only such files keep it ([`row_shows_peek_toggle`]). It
    /// never takes the row press.
    fn tile_caret(
        &self,
        pos: usize,
        path: &str,
        is_dir: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let capability = self.state.capability();
        let can_peek = match self.state.tree().and_then(|t| t.entry_row(pos)) {
            Some(PeekRow::Entry { can_peek, .. }) => *can_peek,
            _ => is_dir && folder_peek::can_peek_at(capability, 0),
        };
        let carets = self.carets_shown(cx);
        if !(carets && can_peek || row_shows_peek_toggle(carets, is_dir, can_peek)) {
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
        let el = div()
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
            .cursor_pointer()
            .map(|d| match &tk.bevel {
                Some(b) => d.child(bevel::fold_box(open, bevel::TILE_FOLD, b, tk)),
                None => d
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
                    .hover(move |s| s.border_color(accent))
                    .child(Icon::new(icon).with_size(tk.px(11.))),
            });
        Some(
            Self::own_press(el, cx, move |this, cx| this.toggle_peek(&target, cx))
                .into_any_element(),
        )
    }

    /// The sides of the open panels as last laid out.
    pub(super) fn tile_model_sides(&self) -> Option<&HashMap<String, BandSide>> {
        (self.state.drawn_view() == ViewMode::Tiles && !self.state.peek.tile_sides.is_empty())
            .then_some(&self.state.peek.tile_sides)
    }

    pub(super) fn render_tiles(
        &mut self,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(model) = self.tile_model() {
            // Sides are remembered while their folders stay open (§9.1).
            self.state.peek.tile_sides = model
                .panels
                .iter()
                .map(|(p, s)| (p.clone(), s.side))
                .collect();
            self.anchor_tiles(&model, false, cx);
            return self.render_tile_panels(model, false, tk, window, cx);
        }
        if self.tile_anchor.leaving_panels() {
            self.anchor_tiles(&self.flat_tile_model(), true, cx);
        }
        self.tile_anchor.forget_layout();
        if self.tile_glide(cx).is_some() {
            // The rows closing up after the last panel.
            return self.render_tile_panels(self.flat_tile_model(), true, tk, window, cx);
        }
        let grid = self.tile_grid();
        let metrics = tile_panels::RowMetrics {
            columns: grid.columns,
            width: self.tile_row_width(grid.rows),
            gap: self.state.tile_layout.gap,
            tile_height: self.state.tile_layout.height,
        };
        let list = uniform_list(
            "tile-rows",
            grid.rows,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let tk = Tokens::in_window(window, cx);
                let now = AppState::now_ms();
                range
                    .map(|r| {
                        // Rows `rowHeight` apart (`itemHeight=
                        // {layout.rowHeight}`), each on its own snapped
                        // edges (`item_pitch`, `row_edges`): a rounded
                        // pitch drifted from the peek layout's rows (0.5px
                        // a row at 50%).
                        div()
                            .w_full()
                            // The list's pitched row (`item_pitch`).
                            .h_full()
                            .relative()
                            .children((0..grid.columns).filter_map(|column| {
                                let x = tile_panels::cell_x(column, &metrics);
                                let tile = match grid.at(r, column)? {
                                    Some(pos) => this.tile(pos, now, x.1 - x.0, &tk, cx)?,
                                    None => this.render_tile_create(&tk, cx),
                                };
                                Some(tile_cell(x, &tk).h_full().child(tile))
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
        .pb(tk.px(self.clipboard_room));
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

    /// The panel layout, or while its rows glide the plain grid (`flat`,
    /// in that grid's scroll).
    fn render_tile_panels(
        &mut self,
        model: TileModel,
        flat: bool,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let total = model.offsets.last().copied().unwrap_or(0.0);
        let model = &match self.tile_glide(cx) {
            Some(glide) => {
                window.request_animation_frame();
                glide.frame(model, cx.background_executor().now())
            }
            None => model,
        };
        let handle = match flat {
            true => self.rows_scroll.0.borrow().base_handle.clone(),
            false => self.peek.tiles_scroll.clone(),
        };
        let now = AppState::now_ms();
        let c = model.metrics.columns.max(1);
        let view = self.design_viewport().1;
        let scroll = self.tiles_scroll_top(flat);
        let offsets = &model.offsets;
        let mut children: Vec<AnyElement> = Vec::new();
        for (g, geometry) in model.geometry.iter().enumerate() {
            let (g0, g1) = (offsets[g], offsets[g] + geometry.height);
            if g1 < scroll - 200.0 || g0 > scroll + view + 200.0 {
                continue;
            }
            let row_y = GRID_TOP + g0 + geometry.row_top;
            let group_top = GRID_TOP + g0;
            // Outlines first, so tiles and panels paint over them.
            for o in tile_outline::group_outlines(geometry, &model.metrics) {
                children.push(outline_element(
                    &o,
                    group_top,
                    self.tile_outline_hot(&o.path),
                    tk,
                ));
                // A temporary panel's tab across the band gap belongs to
                // no element: a bridge keeps it inside the peek and takes
                // its drops (`outline-bridge-hit`, `[data-spring-bridge]`).
                if let Some(r) = o.bridge.filter(|_| self.state.is_spring_open(&o.path)) {
                    let el = div()
                        .absolute()
                        .left(tk.px(GRID_X + r.x0))
                        .top(tk.px(group_top + r.y0))
                        .w(tk.px(r.x1 - r.x0))
                        .h(tk.px(r.y1 - r.y0));
                    children.push(
                        self.spring_zone(el, o.path.clone(), Zone::Bridge, cx)
                            .into_any_element(),
                    );
                }
                if let Some(ribbon) = &o.ribbon {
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
                        tile_cell((x0, x1), tk)
                            .top(top)
                            .h(height)
                            .child(tile)
                            .into_any_element(),
                    );
                }
            }
            for b in &geometry.boxes {
                children.extend(self.tile_panel(model, b, GRID_TOP + g0, now, tk, cx));
            }
        }
        let panels = div()
            .id("tile-panels")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(tk.px(total + 2.0 * GRID_TOP + self.clipboard_room))
                    .child(self.scroller_probe())
                    .children(children),
            );
        crate::ui::scrollbar::with_vertical(panels, "tiles-vbar", &handle, tk)
    }

    /// An open folder's panel: its grid of tiles scrolling inside the box,
    /// a stacked panel's label, and "+N more".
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
        // The visible content rows, plus one past the bottom.
        let first_row = ((top - pad_top) / row_height).floor().max(0.0) as usize;
        let last_row = ((top + b.height) / row_height).ceil().max(0.0) as usize + 1;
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
        // The panel's surface is `pressed` over the pane (its outline's
        // fill).
        let fades = scroll_fades(
            "tile-panel-fade",
            path,
            (spec.content_height, b.height, top),
            tk.c(|t| t.pressed.over(t.background)),
            tk,
        );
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
            .rounded(tk.fixed_radius(tile_panels::R_PANEL))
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
                if list_flow::card_wheel_consumes(0.0, dy, false, current, max) {
                    this.peek
                        .panel_scroll
                        .insert(scroll_path.clone(), (current + dy).clamp(0.0, max));
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .children(message)
            .children(tiles)
            .children(fades);
        // A press in the panel between tiles is not the grid's background.
        let panel = self.claim_press(panel, cx);
        out.push(self.drop_into(panel, target, cx).into_any_element());
        if let Some((x0, width)) = b.label {
            out.push(self.stacked_label(spec, x0, width, group_top + b.top, tk, cx));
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
                    // Clear of the panel's edge, which it stands on.
                    .when_some(tk.bevel, |d, b| {
                        d.px(tk.px(4.))
                            .flex()
                            .items_center()
                            .bg(crate::ui::theme::hsla(b.well))
                            .text_color(crate::ui::theme::hsla(b.idle_ink))
                    })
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
        let key_members = members.clone();
        let key_own = own.clone();
        let row_height = model.row_height;
        let pill = div()
            .id(SharedString::from(format!("tile-panel-grip-pill-{path}")))
            .test_support()
            .w(tk.px(38.))
            .h(tk.px(4.))
            .rounded(tk.radius(2.))
            .map(|d| match &tk.bevel {
                Some(b) => bevel::raised(d, b, tk).h(tk.px(bevel::GRIP)),
                None => d
                    .bg(tk.c(|t| t.text_tertiary.mix_transparent(35.0)))
                    .group_hover("tile-grip", |s| {
                        s.bg(tk.c(|t| t.text_tertiary.mix_transparent(70.0)))
                    }),
            });
        // PS-39a, `gripKeyHeight`: an arrow moves the far edge one tile row.
        let on_key = move |this: &mut Self, key, cx: &mut Context<Self>| {
            let height = range.after_key(key, row_height, bounds);
            if (height - range.height).abs() >= 0.5 {
                this.set_band_height(&key_own, &key_members, height, cx);
            }
        };
        Some(
            self.resize_grip(
                "tile-panel-grip",
                path,
                range.height.round() as f64,
                (bounds.0 as f64, bounds.1.min(range.content) as f64),
                pill,
                on_key,
                tk,
                cx,
            )
            .left(tk.px(GRID_X + b.x0 + b.width / 2.0 - 26.0))
            .top(tk.px(edge - 7.0))
            .group("tile-grip")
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
                        this.set_band_height(&own, &members, height, cx);
                    }
                },
            ))
            .into_any_element(),
        )
    }

    /// The preferred height of every panel of a band (`members`); the row of
    /// `path`, whose grip set it, stays in place.
    fn set_band_height(
        &mut self,
        path: &str,
        members: &[String],
        height: f32,
        cx: &mut Context<Self>,
    ) {
        self.tile_anchor.hold = Some(path.to_string());
        for m in members {
            self.state.peek.tile_heights.insert(m.clone(), height);
        }
        cx.notify();
    }

    /// `.tile-panel-label`: a stacked panel names its folder, with Close.
    fn stacked_label(
        &self,
        spec: &tile_panels::PanelSpec,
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
            .top(tk.px(panel_top - tile_panels::STACKED_LABEL_HEIGHT))
            .w(tk.px(width))
            .h(tk.px(tile_panels::STACKED_LABEL_HEIGHT))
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
                    .cursor_pointer()
                    .map(|d| match &tk.bevel {
                        Some(b) => {
                            bevel::push(d, true, false, tk).child(bevel::glyph("close", b, tk))
                        }
                        None => d.hover(move |s| s.bg(hover)).child(
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Close)
                                .with_size(tk.px(10.)),
                        ),
                    })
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

/// A grid cell (`repeat(columns, minmax(0, 1fr))`) in its row. The plain
/// grid and the panel layout place their tiles by this one rule, so opening
/// a folder moves none by a rounded half pixel (#2508).
fn tile_cell((x0, x1): (f32, f32), tk: &Tokens) -> Div {
    div().absolute().left(tk.px(GRID_X + x0)).w(tk.px(x1 - x0))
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
fn outline_element(o: &PanelOutline, group_top: f32, hot: bool, tk: &Tokens) -> AnyElement {
    let mut outline = o.outline.clone();
    if tk.bevel.is_some() {
        outline.path = tile_outline::squared(&outline.path);
    }
    let (x0, top, bottom) = (outline.x0, outline.top, outline.bottom);
    let scale = tk.scale;
    let fill = tk.c(|t| t.pressed);
    let hair = tk.c(|t| t.surface_stroke);
    let accent = tk.c(|t| t.accent);
    let opacity = if hot || tk.bevel.is_some() { 1.0 } else { 0.78 };
    // With 3D edges it is one plain line with square corners.
    let line = tk.bevel.map(|b| {
        if hot {
            crate::ui::theme::hsla(b.idle_ink)
        } else {
            bevel::ink(&b)
        }
    });
    let hair = line.unwrap_or(hair);
    div()
        .id(SharedString::from(format!("tile-outline-{}", o.path)))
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
                        trace(&mut builder, &outline.path, at, scale);
                        builder.build().ok()
                    };
                    if let Some(p) = build(PathBuilder::fill()) {
                        window.paint_path(p, fill.opacity(opacity));
                    }
                    if let Some(p) = build(PathBuilder::stroke(px(scale))) {
                        window.paint_path(p, hair.opacity(opacity));
                    }
                    if line.is_some() {
                        return;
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

/// The font family, a name, where it differs, label width bits, font size
/// bits and weight.
type LabelKey = (gpui_kit::SharedString, String, usize, u32, u32, bool);

thread_local! {
    /// Laid-out names by (font, name, width, bold): measuring shapes text, and
    /// every visible tile asks each frame. Cleared when it grows large.
    static LABEL_LINES: std::cell::RefCell<HashMap<LabelKey, Vec<String>>> =
        std::cell::RefCell::default();
}

/// A tile name's lines in a label `width` device px wide, shaped as the
/// label paints them: the UI font at 13px (semibold for an open folder) in
/// the body's letter spacing.
pub(super) fn label_lines(
    name: &str,
    diff_at: usize,
    width: f32,
    tk: &Tokens,
    bold: bool,
    cx: &App,
) -> Vec<String> {
    let size = tk.text_px(13.);
    let spacing = tk.body_tracking();
    let family = crate::ui::theme::ui_font_family(cx);
    let key = (
        family.clone(),
        name.to_string(),
        diff_at,
        width.to_bits(),
        f32::from(size).to_bits(),
        bold,
    );
    if let Some(hit) = LABEL_LINES.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let system = WindowTextSystem::new(cx.text_system().clone());
    let mut face = font(family);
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
    let fits = |text: &str| tile_label::natural_lines(text, width, 3, &measure).len() < 3;
    let shown = distinct_name::shorten(name, diff_at, &fits);
    let lines = tile_label::lay_out(&shown, width, 2, &measure);
    LABEL_LINES.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 4096 {
            c.clear();
        }
        c.insert(key, lines.clone());
    });
    lines
}

/// Draws `outline` with `builder`, each point where `at` puts it.
pub(super) fn trace(
    builder: &mut PathBuilder,
    outline: &[Seg],
    at: impl Fn((f32, f32)) -> Point<Pixels>,
    scale: f32,
) {
    for seg in outline {
        match *seg {
            Seg::Move(x, y) => builder.move_to(at((x, y))),
            Seg::Line(x, y) => builder.line_to(at((x, y))),
            Seg::Arc { r, sweep, to } => {
                let radii = point(px(r * scale), px(r * scale));
                builder.arc_to(radii, px(0.), false, sweep, at(to));
            }
            Seg::Quad { ctrl, to } => builder.curve_to(at(to), at(ctrl)),
            Seg::Cubic { c1, c2, to } => builder.cubic_bezier_to(at(to), at(c1), at(c2)),
            Seg::Close => builder.close(),
        }
    }
}
