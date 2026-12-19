//! The List view. Folder Peek off: the classic row-major grid
//! (`ListView.svelte`, `effectiveListColumns`). Folder Peek on: the column
//! flow (`ListColumnsView.svelte`, #1240): an open top-level folder becomes a
//! scrolling card under its header, "+N more" spills it below the header and
//! then flows it in full, and Less returns it to the card (#1360, #1365).
//! Layout, stages and keyboard moves are `domain::list_flow`.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::peek::{CardGripDrag, CaretGeometry, Grip};
use super::{InlineEdit, PaneView};
use crate::domain::folder_peek::{self, PeekRow};
use crate::domain::list_flow::{
    self, Card, GripKey, ItemKind, ListKey, ListModel, ListMove, ListStage, Placement,
    COLUMN_STRIDE, COLUMN_WIDTH, PADDING_X, PADDING_Y,
};
use crate::domain::navigation::{FocusMove, NavKey, NavModifiers, NavOutcome, ViewMode};
use crate::domain::selection::SelectionChange;
use crate::domain::{paths, wire};
use crate::ui::a11y_probe::probe;
use crate::ui::app_state::AppState;
use crate::ui::scrollbar::{self, ModelScroll};
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// Classic List: 4px between columns.
const CLASSIC_GAP: f32 = 4.0;

impl PaneView {
    /// The column-flow model while peeks are open in List with Folder Peek
    /// on. Without open peeks every item is one slot, which the plain flow
    /// draws directly.
    pub(super) fn list_model(&self) -> Option<ListModel> {
        if self.state.view != ViewMode::List {
            return None;
        }
        let tree = self.state.tree()?;
        Some(list_flow::build_model(
            &tree.rows,
            self.is_creating(),
            self.flow_rows(),
            &self.state.peek.list,
            &self.state.peek.spring.open,
        ))
    }

    /// The bridges of temporary cards that started the next column
    /// (`springWrapBridges`).
    pub(super) fn list_spring_bridges(&self, model: &ListModel) -> Vec<list_flow::SpringBridge> {
        list_flow::spring_wrap_bridges(
            model,
            &self.state.peek.spring.open,
            self.state.row_metrics.list_slot,
        )
    }

    /// A spring card that started the next column is revealed (the least
    /// sideways scroll that shows its column): its bridges span both
    /// columns, so the pointer stays inside the peek.
    pub(super) fn reveal_spring_card(&mut self, path: &str) {
        let Some(model) = self.list_model() else {
            return;
        };
        if !list_flow::spring_card_wrapped(&self.list_spring_bridges(&model), path) {
            return;
        }
        let slot = model
            .items
            .iter()
            .position(|item| item.card.as_ref().is_some_and(|c| c.path == path))
            .map(|index| &model.layout.by_index[index])
            .map(|p| (p.column, p.row));
        if let Some((column, row)) = slot {
            self.reveal_flow_slot(column, row);
        }
    }

    /// Classic List columns: the setting, or as many max-width columns as fit.
    pub(super) fn classic_list_columns(&self, cx: &App) -> usize {
        let settings = &AppState::get(cx).settings;
        let width = self.design_viewport().0 - 2.0 * PADDING_X;
        list_flow::classic_columns(
            settings.list_view_columns,
            width,
            settings.list_column_max_width,
        )
    }

    /// The visible entries' places in the List flow, for a split's glide
    /// (`reflow`): design px within the list's viewport. `None` while open
    /// Folder Peek cards shape the flow (they opt out, as in the WebView).
    pub(super) fn list_places(&self, cx: &App) -> Option<crate::domain::entry_reflow::Positions> {
        if !AppState::get(cx).settings.folder_peek {
            let grid = self.classic_grid(cx);
            let gutter = if grid.overflows { self.gutter } else { 0.0 };
            let row = self.design_viewport().0 - 2.0 * PADDING_X - gutter;
            let track = crate::domain::tile_grid::track(row, grid.columns, CLASSIC_GAP);
            let pitch = self.state.row_metrics.list_slot;
            return Some(self.grid_places(
                grid,
                (PADDING_X, PADDING_Y),
                (track + CLASSIC_GAP, pitch),
            ));
        }
        if self.list_model().is_some() {
            return None;
        }
        // Column-major: `flow_rows` slots a column.
        let rows = self.flow_rows().max(1);
        let creating = usize::from(self.is_creating());
        let count = self.state.len() + creating;
        let (first, last) = self.visible_columns(count.div_ceil(rows));
        let scroll_x = -(self.flow_scroll.offset().x.to_f64() as f32) / self.zoom.max(0.01);
        Some(
            (first * rows..(last * rows).min(count))
                .filter_map(|at| {
                    let pos = at.checked_sub(creating)?;
                    let (x, y) = self.flow_place(at / rows, at % rows);
                    Some((self.state.path_at(pos), (x - scroll_x, y)))
                })
                .collect(),
        )
    }

    /// The List with Folder Peek off ([`super::reflow::Grid`]): rows of
    /// `classic_columns` cells; the gutter while the rows overflow, from
    /// the listing and the list's size (read from the extent the last
    /// frame painted, a new folder's first frame kept the old folder's
    /// gutter, USER-5).
    fn classic_grid(&self, cx: &App) -> super::reflow::Grid {
        let zoom = self.zoom.max(0.01);
        let slot = (self.state.row_metrics.list_slot * zoom).round();
        let height = f32::from(self.list_bounds.get().size.height) - (PADDING_Y * zoom).round();
        self.grid(self.classic_list_columns(cx), |rows| {
            rows as f32 * slot > height
        })
    }

    /// The cell holding an open card's content offset (the card's bar drags
    /// it too).
    fn card_cell(&self, path: &str) -> std::rc::Rc<std::cell::Cell<f32>> {
        self.peek
            .card_scroll
            .borrow_mut()
            .entry(path.to_string())
            .or_default()
            .clone()
    }

    /// The content offset of an open card.
    pub(super) fn card_top(&self, path: &str) -> f32 {
        self.peek
            .card_scroll
            .borrow()
            .get(path)
            .map_or(0.0, |c| c.get())
    }

    /// List keys while the flow holds cards (`resolveListMove`).
    pub(super) fn list_flow_nav(
        &self,
        model: &ListModel,
        key: NavKey,
        mods: NavModifiers,
        cursor: Option<usize>,
    ) -> Option<Option<NavOutcome>> {
        let key = match key {
            NavKey::Up => ListKey::Up,
            NavKey::Down => ListKey::Down,
            NavKey::Left => ListKey::Left,
            NavKey::Right => ListKey::Right,
            NavKey::Home => ListKey::Home,
            NavKey::End => ListKey::End,
            NavKey::PageUp => ListKey::PageUp,
            NavKey::PageDown => ListKey::PageDown,
        };
        let width = self.design_viewport().0;
        let scroll_of = |p: &str| self.card_top(p);
        let slot = self.state.row_metrics.list_slot;
        match list_flow::resolve_move(
            key, mods.shift, mods.ctrl, model, cursor, width, slot, &scroll_of,
        )? {
            ListMove::Handled => Some(None),
            ListMove::Focus {
                index,
                extend,
                preserve,
            } => Some(Some(NavOutcome::Focus(FocusMove {
                index,
                change: if extend {
                    SelectionChange::Extend
                } else if preserve {
                    SelectionChange::Preserve
                } else {
                    SelectionChange::Replace
                },
            }))),
        }
    }

    /// Scrolls the flow to entry `pos`'s column and, inside a card, the card
    /// to its row (`cardRevealTop`).
    pub(super) fn reveal_list_entry(&mut self, pos: usize) {
        let Some(model) = self.list_model() else {
            let rows = self.flow_rows();
            self.reveal_flow_slot(pos / rows, pos % rows);
            return;
        };
        let Some(item) = model.entry_item.get(pos).copied().flatten() else {
            return;
        };
        let at = model.layout.by_index[item];
        self.reveal_flow_slot(at.column, at.row);
        if let (Some(card), Some(offset)) = (&model.items[item].card, model.entry_offset[pos]) {
            let top = list_flow::card_reveal_top(
                offset,
                card.visible_rows,
                self.card_top(&card.path),
                self.state.row_metrics.list_slot,
            );
            self.card_cell(&card.path).set(top);
        }
    }

    /// Sets an open folder's List stage: "+N more" (spill, then full) or
    /// Less (back to the card).
    pub(super) fn set_list_stage(
        &mut self,
        path: &str,
        stage: Option<ListStage>,
        cx: &mut Context<Self>,
    ) {
        self.state.peek.list.set_stage(path, stage);
        self.peek.card_scroll.borrow_mut().remove(path);
        self.reveal_cursor();
        cx.notify();
    }

    pub(super) fn render_list(&mut self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        if !AppState::get(cx).settings.folder_peek {
            return self.render_list_classic(tk, cx);
        }
        let (width, children) = match self.list_model() {
            Some(model) => self.render_list_cards(&model, tk, cx),
            None => self.render_list_plain(tk, cx),
        };
        let short = self.flow_short();
        let slot = self.state.row_metrics.list_slot;
        let content_h = 2.0 * PADDING_Y + self.flow_rows() as f32 * slot;
        let flow = div()
            .id("list-flow")
            .test_support()
            .role(Role::Tree)
            .aria_label("Files")
            // A short pane scrolls down to its 4-row floor too
            // (`.list-scroller.short`, DV-PR1-1). The wheel's vertical to
            // sideways mapping is the canvas's own (below); natively a
            // vertical wheel moves only a vertical scroller.
            .when(short, |d| d.overflow_scroll())
            .when(!short, |d| d.overflow_x_scroll())
            .restrict_scroll_to_axis()
            .track_scroll(&self.flow_scroll)
            // A grip drag ends on release, wherever the pointer is.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_grip(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_grip(cx)),
            )
            .on_drag_move::<CardGripDrag>(cx.listener(
                |this, e: &DragMoveEvent<CardGripDrag>, _, cx| {
                    let Some(grip) = this.peek.grip.clone() else {
                        return;
                    };
                    let scale = Tokens::get(cx).scale;
                    let delta = (f32::from(e.event.position.y) - grip.start_y) / scale;
                    let rows = list_flow::grip_rows(
                        grip.start_rows,
                        delta,
                        grip.content,
                        this.flow_rows(),
                        grip.limit,
                        this.state.row_metrics.list_slot,
                    );
                    if rows != grip.rows {
                        // Heights persist per folder (`rememberCardRows`).
                        this.state.peek.list.remember_rows(&grip.path, rows);
                        this.peek.grip = Some(Grip { rows, ..grip });
                        cx.notify();
                    }
                },
            ))
            .child(
                div()
                    .id("list-canvas")
                    .test_support()
                    .relative()
                    .when(short, |d| d.h(tk.px(content_h)))
                    .when(!short, |d| d.h_full())
                    .w(tk.px(2.0 * PADDING_X + width))
                    // The canvas's listener runs before the flow's native
                    // scroll (children's bubble first), so a wheel it maps
                    // sideways is applied once (`listWheelStep`).
                    .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                        this.flow_wheel(e, short, cx)
                    }))
                    .child(self.scroller_probe())
                    .children(children),
            );
        if !short {
            return crate::ui::scrollbar::with_horizontal(
                probe(flow.size_full()),
                "list-hbar",
                &self.flow_scroll,
                tk,
            );
        }
        // Short: both bars, each in a gutter the flow's viewport leaves
        // (`::-webkit-scrollbar`), so rows scrolled past an edge never paint
        // under a bar.
        let area = self.list_bounds.get().size;
        let gutter = tk.t.scrollbar().gutter;
        let (v_gutter, h_gutter) = crate::ui::scrollbar::gutters(
            ((2.0 * PADDING_X + width) * tk.scale, content_h * tk.scale),
            (f32::from(area.width), f32::from(area.height)),
            gutter * tk.scale,
        );
        let right = if v_gutter { tk.px(gutter) } else { px(0.) };
        let bottom = if h_gutter { tk.px(gutter) } else { px(0.) };
        div()
            .relative()
            .size_full()
            .child(probe(
                flow.absolute().top_0().left_0().right(right).bottom(bottom),
            ))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom(bottom)
                    .child(crate::ui::scrollbar::vertical(
                        "list-vbar",
                        &self.flow_scroll,
                        tk,
                    )),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(crate::ui::scrollbar::horizontal(
                        "list-hbar",
                        &self.flow_scroll,
                        tk,
                    )),
            )
            .into_any_element()
    }

    /// A wheel over the column flow (`use-list-columns` `wheel`): a
    /// vertical-dominant wheel scrolls sideways in whole pixels; in a short
    /// pane it scrolls the flow down instead, natively.
    fn flow_wheel(&mut self, e: &ScrollEvent, short: bool, cx: &mut Context<Self>) {
        // The flow's own wheel stops the event, so it releases a keyboard
        // reveal's hold on the scroll here.
        self.release_reveal();
        // GPUI's deltas are positive up/left; the DOM's down/right.
        let (dx, dy, lines) = match e.delta {
            ScrollDelta::Pixels(p) => (-f32::from(p.x), -f32::from(p.y), false),
            ScrollDelta::Lines(p) => (-p.x, -p.y, true),
        };
        if short && dy.abs() > dx.abs() {
            return;
        }
        let scale = Tokens::get(cx).scale;
        let off = self.flow_scroll.offset();
        let max = f32::from(self.flow_scroll.max_offset().x);
        let step = list_flow::wheel_step(
            list_flow::Wheel {
                dx,
                dy,
                lines,
                ctrl: e.modifiers.control,
            },
            self.peek.wheel_carry,
            -f32::from(off.x),
            max,
            self.state.row_metrics.list_slot * scale,
        );
        self.peek.wheel_carry = step.carry;
        if step.consume {
            let x = (-f32::from(off.x) + step.apply).clamp(0.0, max);
            self.flow_scroll.set_offset(point(px(-x), off.y));
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn end_grip(&mut self, cx: &mut Context<Self>) {
        if self.peek.grip.take().is_some() {
            cx.notify();
        }
    }

    /// One List entry row: caret, icon and name with its depth indent. A
    /// `grid_column` (1-based) makes it a cell of the classic grid
    /// (`ListView.svelte`); without one it is a tree item of the peek tree
    /// (`ListColumnsView.svelte`).
    #[allow(clippy::too_many_arguments)]
    fn list_entry(
        &self,
        pos: usize,
        depth: usize,
        expanded: bool,
        grid_column: Option<usize>,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ask_empty(pos, cx);
        let texts = self.entry_texts(pos, now, cx)?;
        let selected = self.state.selection.is_selected(&texts.path);
        let editing = matches!(&self.state.edit, Some(InlineEdit::Rename { path, .. }) if *path == texts.path);
        let deco = self.peek_deco(
            &texts.path,
            depth,
            expanded,
            texts.is_dir,
            CaretGeometry::LIST,
            tk,
            cx,
        );
        let metrics = self.state.row_metrics;
        let row = self
            .row_shell(pos, &texts, selected, tk, cx)
            .aria_label(wire::display(paths::basename(&texts.path)))
            .aria_selected(selected);
        let row = match grid_column {
            Some(column) => row.role(Role::GridCell).aria_column_index(column),
            // With Folder Peek on the List reads as a tree
            // (`folder-peek-list.spec.ts`): level, sibling position (open
            // peeks or not, `list-column-flow.spec.ts`) and, for folders,
            // whether the peek is open.
            None => row
                .role(Role::TreeItem)
                .aria_level(depth + 1)
                .when(texts.is_dir, |row| row.aria_expanded(expanded))
                .when_some(self.state.sibling_position(pos), |row, (position, size)| {
                    row.aria_position_in_set(position).aria_size_of_set(size)
                }),
        };
        Some(
            probe(
                row
                    // `.list-entry`: 26px tall, centred in its 30px slot (58
                    // in 62 with row thumbnails); a classic `.list-item` at
                    // its slot's top (PIX-4(m)).
                    .w_full()
                    .map(|d| match grid_column {
                        Some(_) => d.h(tk.px(metrics.list_classic_entry)),
                        None => d
                            .h(tk.px(metrics.list_entry))
                            .my(tk.px((metrics.list_slot - metrics.list_entry) / 2.0)),
                    })
                    .flex()
                    .items_center()
                    .px(tk.px(8.))
                    .text_size(tk.text_px(13.))
                    .child(self.name_cell_with(pos, &texts, editing, tk, deco, cx)),
            )
            .into_any_element(),
        )
    }

    /// Peek off: rows of `columns` equal cells, filled left to right, read
    /// as a grid (`ListView.svelte`).
    fn render_list_classic(&mut self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        // The create row takes the first cell (`NEW_FOLDER_SENTINEL`).
        let super::reflow::Grid {
            columns,
            creating,
            count,
            rows,
            overflows,
        } = self.classic_grid(cx);
        self.peek.classic_columns = Some(columns);
        let row_count = rows;
        let slot_h = self.state.row_metrics.list_slot;
        let list = uniform_list(
            "list-rows",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                let tk = Tokens::get(cx);
                let now = AppState::now_ms();
                let moment = cx.background_executor().now();
                range
                    .map(|r| {
                        let start = r * columns;
                        let end = (start + columns).min(count);
                        let cells = (start..start + columns).map(|at| {
                            let cell = div().flex_1().min_w_0();
                            let item = match at.checked_sub(creating) {
                                _ if at >= end => None,
                                Some(pos) => this.list_entry(
                                    pos,
                                    0,
                                    false,
                                    Some(at - start + 1),
                                    now,
                                    &tk,
                                    cx,
                                ),
                                None => Some(this.render_list_create_row(false, &tk, cx)),
                            };
                            // A split's glide (RN-11).
                            let cell = super::reflow::glided(
                                cell,
                                this.glide_offset(at, creating, moment),
                                tk.scale,
                            );
                            match item {
                                Some(entry) => cell.child(entry),
                                None => cell,
                            }
                        });
                        probe(
                            div()
                                .id(("list-row", r))
                                .role(Role::Row)
                                .aria_row_index(r + 1)
                                .w_full()
                                .h(tk.px(slot_h))
                                .flex()
                                .gap(tk.px(CLASSIC_GAP))
                                .px(tk.px(PADDING_X))
                                .children(cells),
                        )
                        .into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.rows_scroll)
        .size_full()
        .pt(tk.px(PADDING_Y))
        .when(overflows, |l| l.pr(tk.px(tk.t.scrollbar().gutter)));
        crate::ui::scrollbar::with_vertical(
            probe(
                div()
                    .id("list-grid")
                    .role(Role::Grid)
                    .aria_label("Files")
                    .aria_row_count(row_count)
                    .aria_column_count(columns)
                    .size_full()
                    .relative()
                    // The rows' viewport (the list clips its rows there too).
                    .overflow_hidden()
                    .child(self.scroller_probe())
                    .child(list),
            ),
            "list-vbar",
            &self.rows_scroll,
            tk,
        )
    }

    /// Peek on, nothing open: one slot per entry, column-major, after the
    /// create row's slot while one is being named.
    fn render_list_plain(&mut self, tk: &Tokens, cx: &mut Context<Self>) -> (f32, Vec<AnyElement>) {
        self.peek.classic_columns = None;
        let rows = self.flow_rows();
        let creating = usize::from(self.is_creating());
        let count = self.state.len() + creating;
        let columns = count.div_ceil(rows);
        let (first, last) = self.visible_columns(columns);
        let now = AppState::now_ms();
        let moment = cx.background_executor().now();
        let children = (first..last)
            .flat_map(|c| (c * rows..((c + 1) * rows).min(count)).map(move |at| (c, at)))
            .filter_map(|(c, at)| {
                let item = match at.checked_sub(creating) {
                    Some(pos) => self.list_entry(pos, 0, false, None, now, tk, cx)?,
                    None => self.render_list_create_row(true, tk, cx),
                };
                // A split's glide (RN-11) moves the slot.
                let offset = self.glide_offset(at, creating, moment);
                Some(
                    self.slot(c, at - c * rows, offset, tk)
                        .child(item)
                        .into_any_element(),
                )
            })
            .collect();
        (columns as f32 * COLUMN_STRIDE, children)
    }

    /// The first and past-the-end columns the viewport shows.
    fn visible_columns(&self, columns: usize) -> (usize, usize) {
        let width = self.design_viewport().0;
        let scroll_x = -(self.flow_scroll.offset().x.to_f64() as f32) / self.zoom.max(0.01);
        let first = ((scroll_x / COLUMN_STRIDE).floor().max(0.0) as usize).min(columns);
        let last = (((scroll_x + width) / COLUMN_STRIDE).ceil() as usize + 1).min(columns);
        (first, last)
    }

    /// Where the flow's slot at `column` and `row` sits (`.list-place`),
    /// in design px within the flow.
    fn flow_place(&self, column: usize, row: usize) -> (f32, f32) {
        let slot = self.state.row_metrics.list_slot;
        (
            PADDING_X + column as f32 * COLUMN_STRIDE,
            PADDING_Y + row as f32 * slot,
        )
    }

    /// `.list-place`: a 260px slot at its column and row, drawn `offset`
    /// from its place.
    fn slot(&self, column: usize, row: usize, offset: (f32, f32), tk: &Tokens) -> Div {
        let (x, y) = self.flow_place(column, row);
        div()
            .absolute()
            .left(tk.px(x + offset.0))
            .top(tk.px(y + offset.1))
            .w(tk.px(COLUMN_WIDTH))
    }

    /// Peek on with open folders: the flowed items, cards included.
    fn render_list_cards(
        &mut self,
        model: &ListModel,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> (f32, Vec<AnyElement>) {
        self.peek.classic_columns = None;
        let columns = model.layout.columns.len();
        let (first, last) = self.visible_columns(columns);
        let now = AppState::now_ms();
        let carets = self.carets_shown(cx);
        let mut children: Vec<AnyElement> = model.layout.columns[first..last]
            .iter()
            .flatten()
            .filter_map(|placement| self.list_item(model, *placement, carets, now, tk, cx))
            .collect();
        // `.list-spring-bridge`: transparent, inside its temporary peek.
        for (i, bridge) in self.list_spring_bridges(model).into_iter().enumerate() {
            let el = div()
                .id(SharedString::from(format!(
                    "list-spring-bridge-{i}-{}",
                    bridge.path
                )))
                .absolute()
                .left(tk.px(PADDING_X + bridge.left))
                .top(tk.px(PADDING_Y + bridge.top))
                .w(tk.px(bridge.width))
                .h(tk.px(bridge.height));
            children.push(self.spring_bridge(el, bridge.path, 0.0).into_any_element());
        }
        (columns as f32 * COLUMN_STRIDE, children)
    }

    fn list_item(
        &self,
        model: &ListModel,
        placement: Placement,
        carets: bool,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tree = self.state.tree()?;
        let item = &model.items[placement.index];
        let slot = self.slot(placement.column, placement.row, (0.0, 0.0), tk);
        match &item.kind {
            ItemKind::Create => Some(
                slot.child(self.render_list_create_row(true, tk, cx))
                    .into_any_element(),
            ),
            ItemKind::State(row) => match tree.rows.rows.get(*row)? {
                PeekRow::State {
                    parent,
                    depth,
                    message,
                } => Some(
                    slot.child(self.list_state_row(parent, *depth, message, carets, tk, cx))
                        .into_any_element(),
                ),
                PeekRow::LineageGroup {
                    key,
                    depth,
                    expanded,
                    label,
                    count,
                    ..
                } => Some(
                    slot.child(
                        self.list_lineage_group_row(key, *depth, *expanded, label, *count, tk, cx),
                    )
                    .into_any_element(),
                ),
                PeekRow::Entry { .. } => None,
            },
            ItemKind::More { path, count, .. } => {
                // A spill's last slot: everything across columns (#1365).
                let target = path.clone();
                let more = self
                    .more_button(path, *count, "Show all items across columns", tk)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_list_stage(&target, Some(ListStage::Full), cx)
                    }));
                let pad = (if carets { 27.0 } else { 11.0 }) + folder_peek::LIST_INDENT;
                let surface = div()
                    .id(SharedString::from(format!("list-spill-more-{path}")))
                    .h(tk.px(self.state.row_metrics.list_slot))
                    .flex()
                    .items_center()
                    .pl(tk.px(pad))
                    .child(more);
                Some(
                    slot.child(self.drop_into(surface, path.clone(), cx))
                        .into_any_element(),
                )
            }
            ItemKind::Entry(entry) => {
                let row = *tree.rows.entry_rows.get(*entry)?;
                let PeekRow::Entry {
                    path,
                    depth,
                    expanded,
                    ..
                } = tree.rows.rows.get(row)?
                else {
                    return None;
                };
                let header = self.list_entry(*entry, *depth, *expanded, None, now, tk, cx)?;
                let stage = self.state.peek.list.stage(path);
                let mut slot = slot.child(header);
                if let Some(card) = &item.card {
                    slot = slot.child(self.card_body(model, card, carets, now, tk, cx));
                    slot = slot.children(self.card_controls(card, placement, tk, cx));
                } else if item.open_header && stage.is_some() && *depth == 0 {
                    // Expanded stages have no grip: Less is their way back.
                    let target = path.clone();
                    slot = slot.child(
                        self.more_button(path, 0, "Return to a resizable card", tk)
                            .absolute()
                            .top(tk.px(6.))
                            .right(tk.px(8.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_list_stage(&target, None, cx)
                            })),
                    );
                }
                Some(slot.into_any_element())
            }
        }
    }

    /// `.list-card-more`: a small text button ("+N more", or Less for 0).
    fn more_button(
        &self,
        path: &str,
        count: usize,
        title: &'static str,
        tk: &Tokens,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let (id, label) = if count == 0 {
            (format!("list-less-{path}"), "Less".to_string())
        } else {
            (format!("list-more-{path}"), format!("+{count} more"))
        };
        let hover = tk.c(|t| t.pressed);
        let primary = tk.c(|t| t.text_primary);
        div()
            .id(SharedString::from(id))
            .test_support()
            .h(tk.px(18.))
            .px(tk.px(4.))
            .flex()
            .items_center()
            .rounded(px(4.))
            .text_size(tk.text_px(10.))
            // A `<button>`: `letter-spacing: normal` (UA stylesheet).
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.text_secondary))
            .cursor_pointer()
            .hover(move |s| s.bg(hover).text_color(primary))
            .gtk_tooltip(title)
            // The button, not the row under it, takes the press.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(label.clone().test_text(label))
    }

    /// The grip on a card's bottom edge and its "+N more".
    fn card_controls(
        &self,
        card: &Card,
        placement: Placement,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        // A temporary card's height is never remembered (lesson 1242).
        if self.state.is_spring_open(&card.path) {
            return out;
        }
        let rows = self.flow_rows();
        let content = card.content();
        let top = self.card_top(&card.path);
        let path = card.path.clone();
        let start = card.visible_rows;
        let limit = rows.saturating_sub(placement.row + 1).max(1);
        let dragging = self.peek.grip.as_ref().is_some_and(|g| g.path == card.path);
        let focus = self.peek.grip_focus(&card.path, cx);
        let key_path = card.path.clone();
        let most = list_flow::grip_key_rows(GripKey::End, start, content, rows, limit);
        out.push(
            div()
                .id(SharedString::from(format!("list-grip-{}", card.path)))
                .test_support()
                .track_focus(&focus)
                .role(Role::Splitter)
                .aria_label(format!(
                    "Resize {}",
                    crate::domain::paths::basename(&card.path)
                ))
                .aria_orientation(Orientation::Horizontal)
                .aria_numeric_value(start as f64)
                .aria_min_numeric_value(1.0)
                .aria_max_numeric_value(most as f64)
                .absolute()
                .bottom(tk.px(-5.))
                .left(tk.px(COLUMN_WIDTH / 2.0 - 26.0))
                .w(tk.px(52.))
                .h(tk.px(14.))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::ResizeUpDown)
                .child(
                    div()
                        .w(tk.px(38.))
                        .h(tk.px(4.))
                        .rounded(px(2.))
                        .bg(tk.c(|t| t.text_tertiary))
                        .opacity(if dragging { 0.7 } else { 0.35 }),
                )
                // Separator keys: one row per arrow, Home/End the bounds.
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                    let m = &e.keystroke.modifiers;
                    if m.control || m.alt || m.shift || m.platform {
                        return;
                    }
                    let Some(key) = GripKey::from_key(&e.keystroke.key) else {
                        return;
                    };
                    cx.stop_propagation();
                    let next =
                        list_flow::grip_key_rows(key, start, content, this.flow_rows(), limit);
                    if next != start {
                        this.state.peek.list.remember_rows(&key_path, next);
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        // A press leaves keyboard focus where it was.
                        w.prevent_default();
                        cx.stop_propagation();
                        this.peek.grip = Some(Grip {
                            path: path.clone(),
                            start_rows: start,
                            start_y: f32::from(e.position.y),
                            rows: start,
                            limit,
                            content,
                        });
                    }),
                )
                .on_drag(CardGripDrag, |_, _, _, cx| cx.new(|_| CardGripDrag))
                .into_any_element(),
        );
        let more = list_flow::card_more_count(
            content,
            card.visible_rows,
            top,
            self.state.row_metrics.list_slot,
        );
        if more > 0 {
            let target = card.path.clone();
            let stage = list_flow::more_expansion(self.state.peek.list.stage(&card.path));
            let title = if stage == ListStage::Spill {
                "Show more rows below the folder"
            } else {
                "Show all items across columns"
            };
            out.push(
                self.more_button(&card.path, more, title, tk)
                    .absolute()
                    .bottom(tk.px(-7.))
                    .left(tk.px(COLUMN_WIDTH / 2.0 + 30.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_list_stage(&target, Some(stage), cx)
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    /// A card's scrolling descendants with their guides.
    fn card_body(
        &self,
        model: &ListModel,
        card: &Card,
        carets: bool,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = model;
        let Some(tree) = self.state.tree() else {
            return div().into_any_element();
        };
        let content = card.content();
        let visible = card.visible_rows;
        let slot = self.state.row_metrics.list_slot;
        // `overflow-y: scroll` always reserves the 8px bar gutter (#1920).
        let gutter = tk.px(tk.t.scrollbar().gutter);
        let max = content.saturating_sub(visible) as f32 * slot;
        let top = self.card_top(&card.path).clamp(0.0, max);
        let first = (top / slot).floor() as usize;
        let last = (((top + visible as f32 * slot) / slot).ceil() as usize).min(content);
        let guides = tree
            .rows
            .groups
            .iter()
            .filter(|g| {
                g.start_row >= card.start && g.end_row <= card.end && g.end_row > g.start_row
            })
            .map(|g| {
                let height = (g.end_row - g.start_row) as f32 * slot - 5.0;
                let fade = (height * 0.6).min(64.0) / height.max(1.0);
                div()
                    .absolute()
                    .top(tk.px((g.start_row - card.start) as f32 * slot - 3.0 - top))
                    .h(tk.px(height))
                    .left(tk.px((if carets { 17.25 } else { 18.25 })
                        + g.depth as f32 * folder_peek::LIST_INDENT))
                    .w(tk.px(1.5))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(tk.c(|t| t.accent), 0.),
                        linear_color_stop(tk.c(|t| t.divider), fade.min(1.0)),
                    ))
                    .into_any_element()
            });
        let rows = (first..last)
            .filter_map(|offset| {
                let row = tree.rows.rows.get(card.start + offset)?;
                let el = match row {
                    PeekRow::Entry {
                        entry,
                        depth,
                        expanded,
                        ..
                    } => self.list_entry(*entry, *depth, *expanded, None, now, tk, cx)?,
                    PeekRow::State {
                        parent,
                        depth,
                        message,
                    } => self.list_state_row(parent, *depth, message, carets, tk, cx),
                    PeekRow::LineageGroup {
                        key,
                        depth,
                        expanded,
                        label,
                        count,
                        ..
                    } => self.list_lineage_group_row(key, *depth, *expanded, label, *count, tk, cx),
                };
                Some(
                    div()
                        .absolute()
                        .left_0()
                        .right(gutter)
                        .top(tk.px(offset as f32 * slot - top))
                        .h(tk.px(slot))
                        .child(el)
                        .into_any_element(),
                )
            })
            .collect::<Vec<_>>();
        // `.list-card-scroll`'s mask: an edge with content scrolled past it
        // fades out. GPUI has no alpha mask, so the pane's surface fades in
        // over the content instead (the surface is opaque).
        let (fade_top, fade_bottom) = list_flow::card_fades(content, visible, top, slot);
        let surface = tk.c(|t| t.card.over(t.background));
        let fade = |edge: &str, bottom: bool| {
            div()
                .id(SharedString::from(format!(
                    "list-card-fade-{edge}-{}",
                    card.path
                )))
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
        };
        let fades = [
            fade_top.then(|| fade("top", false)),
            fade_bottom.then(|| fade("bottom", true)),
        ];
        let path = card.path.clone();
        let body = div()
            .id(SharedString::from(format!("list-card-{}", card.path)))
            .test_support()
            .role(Role::Group)
            .aria_label(format!(
                "{} contents",
                wire::display(paths::basename(&card.path))
            ))
            .relative()
            .w_full()
            .h(tk.px(visible as f32 * slot))
            .overflow_hidden()
            .rounded_b(px(8.))
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, w, cx| {
                // A card's wheel stops the event: release the keyboard
                // reveal's hold on the scroll here.
                this.release_reveal();
                let scale = Tokens::get(cx).scale;
                let delta = e.delta.pixel_delta(w.line_height());
                // DOM convention: positive is down.
                let (dx, dy) = (-f32::from(delta.x) / scale, -f32::from(delta.y) / scale);
                let current = this.card_top(&path).clamp(0.0, max);
                if list_flow::card_wheel_consumes(dx, dy, e.modifiers.control, current, max) {
                    this.card_cell(&path).set((current + dy).clamp(0.0, max));
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .children(guides)
            .children(rows)
            .child(scrollbar::vertical(
                SharedString::from(format!("list-card-vbar-{}", card.path)),
                &ModelScroll {
                    top: self.card_cell(&card.path),
                    content: content as f32 * slot,
                    viewport: visible as f32 * slot,
                    scale: tk.scale,
                },
                tk,
            ))
            .children(fades.into_iter().flatten());
        // A press in the card between rows is not the list's background.
        let body = self.claim_press(body, cx);
        self.drop_into(body, card.path.clone(), cx)
            .into_any_element()
    }

    /// `.list-peek-state`: Loading/Empty/Error inside a card or the flow.
    fn list_state_row(
        &self,
        parent: &str,
        depth: usize,
        message: &str,
        carets: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pad = (if carets { 27.0 } else { 11.0 }) + depth as f32 * folder_peek::LIST_INDENT;
        let message = message.to_string();
        let metrics = self.state.row_metrics;
        // `ListPeekState.svelte`: a never-selected tree item one level
        // below its folder.
        let row = div()
            .id(SharedString::from(format!("peek-state-{parent}")))
            .test_support()
            .role(Role::TreeItem)
            .aria_label(message.clone())
            .aria_level(depth + 1)
            .aria_selected(false)
            .w_full()
            .h(tk.px(metrics.list_entry))
            .my(tk.px((metrics.list_slot - metrics.list_entry) / 2.0))
            .flex()
            .items_center()
            .pl(tk.px(pad))
            .text_size(tk.text_px(13.))
            .text_color(tk.c(|t| t.text_tertiary))
            .overflow_hidden()
            .child(message.clone().test_text(message));
        let row = self.claim_press(row, cx);
        probe(self.drop_into(row, parent.to_string(), cx)).into_any_element()
    }

    /// A multi-parent lineage group row ("with B", #1431) inside List view.
    #[allow(clippy::too_many_arguments)]
    fn list_lineage_group_row(
        &self,
        key: &str,
        depth: usize,
        expanded: bool,
        label: &str,
        count: usize,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pad = 11.0 + depth as f32 * folder_peek::LIST_INDENT;
        let toggle_key = key.to_string();
        let text = format!("{label} ({count})");
        let metrics = self.state.row_metrics;
        let row = div()
            .id(SharedString::from(format!("lineage-group-{key}")))
            .test_support()
            .role(Role::TreeItem)
            .aria_label(text.clone())
            .aria_level(depth + 1)
            .aria_expanded(expanded)
            .aria_selected(false)
            .w_full()
            .h(tk.px(metrics.list_entry))
            .my(tk.px((metrics.list_slot - metrics.list_entry) / 2.0))
            .flex()
            .items_center()
            .gap(tk.px(4.0))
            .pl(tk.px(pad))
            .cursor_pointer()
            .text_size(tk.text_px(13.))
            .text_color(tk.c(|t| t.text_secondary))
            .overflow_hidden()
            .child(self.caret(key, expanded, CaretGeometry::LIST, tk, cx))
            .child(text.clone().test_text(text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_lineage_group(&toggle_key, cx);
            }));
        probe(row).into_any_element()
    }
}

use gpui_kit::base::TestTextExt as _;
