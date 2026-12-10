//! The Tiles view. With Folder Peek panels open (#1241) the grid is laid
//! out by `domain::tile_panels`: each open folder's contents sit in a panel
//! in a band below or above its row, or stacked under it, joined to the
//! folder's tile by a tab. Without panels the grid is a plain uniform list.

use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{entry_icon, git_chip, name_color, InlineEdit, PaneView, RowTexts};
use crate::domain::folder_peek::{self, PeekRow};
use crate::domain::navigation::{FocusMove, NavKey, NavModifiers, NavOutcome, ViewMode};
use crate::domain::selection::SelectionChange;
use crate::domain::thumbnails;
use crate::domain::tile_grid;
use crate::domain::tile_label;
use crate::domain::tile_outline::{self, Outline, Seg};
use crate::domain::tile_panels::{
    self, Arrow, BandSide, EntryLocation, PanelSource, TileInput, TileKey, TileModel,
    PANEL_PAD_NEAR, STACKED_LABEL_HEIGHT,
};
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;

/// The grid's side padding and top padding.
const GRID_X: f32 = 8.0;
/// The create tile's place in the panels model's top-level order: no entry
/// has this index.
const CREATE_TILE: usize = usize::MAX;
const GRID_TOP: f32 = 6.0;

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
        let columns = self.tile_columns();
        let (width, height) = self.design_viewport();
        let build = |width: f32| {
            tile_panels::build_model(
                top.clone(),
                &sources,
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
        Some(if total > height {
            build(row - self.gutter)
        } else {
            model
        })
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

    /// One tile's width in the plain grid: the row inside its padding and
    /// the scrollbar's gutter, shared by the tracks (`tile_grid::track`).
    fn classic_tile_width(&self) -> f32 {
        let gutter = if self.rows_scroll.is_scrollable() {
            self.gutter
        } else {
            0.0
        };
        let row = self.design_viewport().0 - 2.0 * GRID_X - gutter;
        tile_grid::track(row, self.tile_columns(), self.state.tile_layout.gap)
    }

    /// Whether tiles draw the selection underline (`.tile-item`), which
    /// takes its height on every tile, selected or not.
    fn tile_bar(&self) -> bool {
        self.layout
            .as_ref()
            .is_none_or(|lt| lt.row_style.other_selected.bar)
    }

    /// A `.tile-item`'s box, shared by the real tiles and the create tile:
    /// a centred column, the size's paddings and side inset, the
    /// icon-to-name gap and the underline's room.
    fn tile_frame<E: Styled>(&self, el: E, tk: &Tokens) -> E {
        let layout = self.state.tile_layout;
        el.flex()
            .flex_col()
            .items_center()
            .pt(tk.px(layout.pad_top))
            .pb(tk.px(layout.pad_bottom))
            .px(tk.px(layout.inset_x))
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
        let (icon, error) = self.create_parts(icon_size, tk);
        let (spacer_icon, _) = self.create_parts(icon_size, tk);
        let spacer = self
            .tile_frame(div(), tk)
            .border_color(transparent_black())
            .invisible()
            .child(spacer_icon)
            .child(div().h(tk.px(thumbnails::TILE_NAME_BLOCK)));
        let tile = self
            .tile_frame(div().id("create-row").test_support(), tk)
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .border_t(tk.px(1.))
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
        let open = self.state.is_expanded(&texts.path);
        // An open folder's tile is its panel's tab (spec §9.3).
        let tab = self
            .tile_model_sides()
            .and_then(|sides| sides.get(&texts.path))
            .copied();
        let label: AnyElement = if editing {
            // The name's own block stays (the tile keeps its height); the
            // box floats over it (A:181).
            let label_width =
                tile_width * tk.scale - 2.0 * f32::from(tk.px(self.state.tile_layout.inset_x));
            self.edit_input
                .as_ref()
                .map(|(field, _)| {
                    self.editor(field, super::EditPlacement::Tile { label_width }, cx)
                })
                .unwrap_or_else(|| div().into_any_element())
        } else {
            // `.name-tiles`: two lines at most, broken as the WebView breaks
            // them (`domain::tile_label`: a word moves whole unless it is
            // wider than a line, and the clamp's ellipsis ends the natural
            // second line). The lines are laid out here, in design px,
            // because GPUI's own wrapping and `line_clamp` do neither.
            //
            // Widths are device px: the text is painted at the rounded
            // `tk.px(13.)` and the label sits inside the rounded insets, so
            // measuring in design px let a line paint wider than its label.
            let width =
                tile_width * tk.scale - 2.0 * f32::from(tk.px(self.state.tile_layout.inset_x));
            let lines = label_lines(&texts.name, width, tk.px(13.), open, cx);
            div()
                .id(SharedString::from(format!("tile-name-{}", texts.path)))
                .test_support()
                .h(tk.px(thumbnails::TILE_NAME_BLOCK))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .text_size(tk.px(13.))
                .line_height(relative(1.4))
                .text_color(name_color(&texts, tk))
                .when(open, |d| d.font_weight(FontWeight::SEMIBOLD))
                .children(
                    lines
                        .into_iter()
                        .map(|l| div().whitespace_nowrap().child(l.clone().test_text(l))),
                )
                .into_any_element()
        };
        let row_radius = self.layout.as_ref().map_or(8.0, |lt| lt.row_style.radius);
        let draw_bar = self.tile_bar();
        let tile_radius = if draw_bar { 12.0 } else { row_radius };
        Some(
            // `.tile-item`: the selected edge is an underline, with the
            // bottom corners nearly square; a tab is square and open on
            // its panel's side, with no underline there. Soft Cards and
            // Hairline Ledger clear the bar and use their own ring/radius.
            self.tile_frame(self.row_shell(pos, selected, tk, cx), tk)
                .border_l(px(0.))
                .rounded(tk.px(tile_radius))
                .when(selected && draw_bar, |d| d.rounded_b(tk.px(2.)))
                .map(|d| match tab {
                    Some(BandSide::Above) => d.rounded_t(px(0.)),
                    Some(_) => d.rounded_b(px(0.)).border_color(transparent_black()),
                    None => d,
                })
                .relative()
                .child(
                    super::ghost_icon(&texts.path, texts.ghost(), selected)
                        .relative()
                        .test_support()
                        .child(
                            match self
                                .tile_thumbnail(pos, &texts, tk, cx)
                                .or_else(|| self.folder_preview(pos, &texts, tk, cx))
                            {
                                Some(thumb) => thumb,
                                None => entry_icon(
                                    tk,
                                    &texts.name,
                                    texts.is_dir,
                                    texts.is_git,
                                    texts.is_symlink,
                                    self.state.tile_layout.icon(),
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
                .child(label)
                // `.tile-item .git-indicator { position: absolute; top: 4px;
                // right: 6px }` is measured from the padding box, inside the
                // tile's 1px border (GPUI draws none there): 5px and 7px.
                .children(
                    git_chip(&texts, tk)
                        .map(|chip| div().absolute().top(tk.px(5.)).right(tk.px(7.)).child(chip)),
                )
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
        let open = self.state.is_expanded(path);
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
            return self.render_tile_panels(&model, tk, cx);
        }
        let columns = self.tile_columns();
        let creating = usize::from(self.is_creating());
        let rows = (self.state.len() + creating).div_ceil(columns);
        let list = uniform_list(
            "tile-rows",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                let tk = Tokens::get(cx);
                let now = AppState::now_ms();
                range
                    .map(|r| {
                        let start = r * columns;
                        let end = (start + columns).min(this.state.len() + creating);
                        div()
                            .w_full()
                            .flex()
                            .gap(tk.px(this.state.tile_layout.gap))
                            .px(tk.px(GRID_X))
                            .pb(tk.px(this.state.tile_layout.gap))
                            // `repeat(columns, minmax(0, 1fr))`: tracks
                            // share the row, and a short last row keeps
                            // the same tracks.
                            .children((start..start + columns).map(|at| {
                                let cell = div().flex_1().min_w_0();
                                let tile = match at.checked_sub(creating) {
                                    _ if at >= end => None,
                                    Some(pos) => {
                                        this.tile(pos, now, this.classic_tile_width(), &tk, cx)
                                    }
                                    None => Some(this.render_tile_create(&tk, cx)),
                                };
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
        .track_scroll(&self.rows_scroll)
        .size_full()
        .pt(tk.px(GRID_TOP))
        .when(self.rows_scroll.is_scrollable(), |l| {
            l.pr(tk.px(tk.t.scrollbar().gutter))
        });
        let rows = self.rows_scroll.clone();
        let watch =
            crate::ui::scrollbar::gutter_watch(rows.is_scrollable(), move || rows.is_scrollable());
        crate::ui::scrollbar::with_vertical(
            div().size_full().child(list).child(watch),
            "tiles-vbar",
            &self.rows_scroll,
            tk,
        )
    }

    fn render_tile_panels(
        &mut self,
        model: &TileModel,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = AppState::now_ms();
        let c = model.metrics.columns.max(1);
        let view = self.design_viewport().1;
        let scroll = -(self.peek.tiles_scroll.offset().y.to_f64() as f32) / self.zoom.max(0.01);
        let total = model.offsets.last().copied().unwrap_or(0.0);
        let fill = tk.c(|t| t.pressed);
        let mut children: Vec<AnyElement> = Vec::new();
        for (g, geometry) in model.geometry.iter().enumerate() {
            let (g0, g1) = (model.offsets[g], model.offsets[g + 1]);
            if g1 < scroll - 200.0 || g0 > scroll + view + 200.0 {
                continue;
            }
            let row_y = GRID_TOP + g0 + geometry.row_top;
            // Outlines and tabs first, so tiles and panels paint over them.
            for b in &geometry.boxes {
                if let Some(outline) =
                    tile_outline::attached_outline(b, &model.metrics, geometry.row_top)
                {
                    // Emphasized while its tile or a tile in its panel is
                    // hovered (#503: immediate).
                    let hot = self
                        .peek
                        .hovered
                        .as_deref()
                        .is_some_and(|h| crate::domain::paths::is_within(h, &b.path));
                    children.push(outline_element(
                        &b.path,
                        outline,
                        b.x0,
                        b.width,
                        GRID_TOP + g0,
                        hot,
                        tk,
                    ));
                    continue;
                }
                // A stacked panel's tab (its ribbon is not ported).
                let (x0, x1) = tile_panels::tab_x(b.col, &model.metrics);
                let (y0, y1) = (row_y, row_y + self.state.tile_layout.height);
                children.push(
                    div()
                        .absolute()
                        .left(tk.px(GRID_X + x0))
                        .w(tk.px(x1 - x0))
                        .top(tk.px(y0))
                        .h(tk.px((y1 - y0).max(0.0)))
                        .bg(fill)
                        .rounded(px(8.))
                        .into_any_element(),
                );
            }
            for (i, &entry) in model.top.iter().enumerate().skip(g * c).take(c) {
                let (x0, x1) = tile_panels::cell_x(i % c, &model.metrics);
                let tile = if entry == CREATE_TILE {
                    Some(self.render_tile_create(tk, cx))
                } else {
                    self.tile(entry, now, x1 - x0, tk, cx)
                };
                if let Some(tile) = tile {
                    children.push(
                        div()
                            .absolute()
                            .left(tk.px(GRID_X + x0))
                            .top(tk.px(row_y))
                            .w(tk.px(x1 - x0))
                            .h(tk.px(self.state.tile_layout.height))
                            .child(tile)
                            .into_any_element(),
                    );
                }
            }
            for b in &geometry.boxes {
                children.extend(self.tile_panel(model, &b.path, GRID_TOP + g0, now, tk, cx));
            }
        }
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
                    .children(children),
            );
        crate::ui::scrollbar::with_vertical(panels, "tiles-vbar", &self.peek.tiles_scroll, tk)
    }

    /// An open folder's panel: its grid of tiles scrolling inside the box,
    /// a stacked panel's label, and "+N more".
    fn tile_panel(
        &self,
        model: &TileModel,
        path: &str,
        group_top: f32,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (Some(spec), Some((_, b))) = (model.panels.get(path), model.panel_box(path)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let max = (spec.content_height - b.height).max(0.0);
        let top = self.panel_top(path).clamp(0.0, max);
        let pad_top = tile_panels::panel_pad_top(b.side);
        let inset = TileModel::panel_inset(spec, b);
        let cols = spec.cols.max(1);
        let row_height = model.row_height;
        let first_row = ((top - pad_top) / row_height).floor().max(0.0) as usize;
        let last_row = ((top + b.height) / row_height).ceil() as usize + 1;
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
                div()
                    .absolute()
                    .left(tk.px(PANEL_PAD_NEAR))
                    .right(tk.px(PANEL_PAD_NEAR))
                    .top(tk.px(pad_top))
                    .h(tk.px(row_height))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(tk.px(12.))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .child(m.clone().test_text(m))
            });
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
            // An attached panel's surface is its outline's (painted under
            // the row); a stacked one draws its own box.
            .when(!tile_outline::is_outlined(b), |d| {
                d.bg(tk.c(|t| t.pressed))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke))
            })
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
            .children(tiles);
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
                    .text_size(tk.px(10.))
                    .text_color(tk.c(|t| t.text_tertiary))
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
        Some(
            div()
                .id(SharedString::from(format!("tile-panel-grip-{path}")))
                .test_support()
                .aria_label(format!("Resize {}", crate::domain::paths::basename(path)))
                .absolute()
                .left(tk.px(GRID_X + b.x0 + b.width / 2.0 - 26.0))
                .top(tk.px(edge - 7.0))
                .w(tk.px(52.))
                .h(tk.px(14.))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::ResizeUpDown)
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
                // Never a tile press, a marquee or a file drag.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
        let count = spec.entries.len();
        let close = spec.path.clone();
        let hover = tk.c(|t| t.pressed);
        div()
            .absolute()
            .left(tk.px(GRID_X + x0))
            .top(tk.px(panel_top - STACKED_LABEL_HEIGHT))
            .w(tk.px(width))
            .h(tk.px(STACKED_LABEL_HEIGHT))
            .flex()
            .items_center()
            .gap(tk.px(7.))
            .pl(tk.px(14.))
            .pr(tk.px(8.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(tk.px(13.))
            .child(entry_icon(tk, &name, true, false, false, 16.))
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
            )
            .into_any_element()
    }
}

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Sizable as _;

/// The tab-and-page outline of an attached panel (#1241, spec §9.3,
/// `TilePanelOutlines.svelte`): the contour's fill, a hairline, and an
/// accent that is solid round the tab and fades into the hairline down the
/// panel. Quiet at 78% unless its folder's tile is hovered. Decorative: it
/// takes no input. The wrapper spans the contour, for tests.
fn outline_element(
    path: &str,
    outline: Outline,
    x0: f32,
    width: f32,
    group_top: f32,
    hot: bool,
    tk: &Tokens,
) -> AnyElement {
    let (top, bottom) = (outline.top, outline.bottom);
    let scale = tk.scale;
    let fill = tk.c(|t| t.pressed);
    let hair = tk.c(|t| t.surface_stroke);
    let accent = tk.c(|t| t.accent);
    let opacity = if hot { 1.0 } else { 0.78 };
    div()
        .id(SharedString::from(format!("tile-outline-{path}")))
        .test_support()
        .absolute()
        .left(tk.px(GRID_X + x0))
        .top(tk.px(group_top + top))
        .w(tk.px(width))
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
                    // The accent's gradient runs over the stroke's bounds
                    // (the contour plus half the line): solid up to the
                    // panel edge the tab leaves, clear `fade` into it.
                    let half = 0.75;
                    let span = (bottom - top + 2.0 * half).max(1.0);
                    let below = outline.accent_clear_at > outline.accent_solid_to;
                    let from_far = |y: f32| {
                        if below {
                            (y - top + half) / span
                        } else {
                            (bottom + half - y) / span
                        }
                    };
                    let solid = accent.opacity(opacity);
                    let gradient = linear_gradient(
                        if below { 180. } else { 0. },
                        linear_color_stop(solid, from_far(outline.accent_solid_to)),
                        linear_color_stop(solid.opacity(0.), from_far(outline.accent_clear_at)),
                    );
                    if let Some(p) = build(PathBuilder::stroke(px(1.5 * scale))) {
                        window.paint_path(p, gradient);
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

/// A tile name's lines in a label `width` device px wide, shaped in the UI
/// font at `size` (semibold for an open folder).
fn label_lines(name: &str, width: f32, size: Pixels, bold: bool, cx: &App) -> Vec<String> {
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
    let mut face = font(crate::ui::theme::UI_FONT);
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
        f32::from(system.layout_line(text, size, &[run], None).width)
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
