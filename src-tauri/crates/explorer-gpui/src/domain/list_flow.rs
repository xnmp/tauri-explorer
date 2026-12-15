//! List views. With Folder Peek on, List is a column flow (#1239) in which
//! an open top-level folder is a card (#1240) or spills its rows into the
//! flow (#1324, #1365). Off, it is the classic row-major grid. Pure layout,
//! stage and keyboard policy ported from `list-column-flow.ts` and
//! `list-cards.ts`, spring-loaded (drag-hover) cards included
//! (`springCardFits`, `springWrapBridges`).

use std::collections::{HashMap, HashSet};

use crate::domain::folder_peek::{PeekRow, PeekRows};

/// The default slot height, column width and gap (CSS px at 100%). Row
/// thumbnails make slots taller (`domain::row_thumbnails::RowMetrics`), so
/// every slot-height policy below takes the slot height it lays out with
/// (`setListSlotHeight`).
pub const SLOT: f32 = 30.0;
pub const COLUMN_WIDTH: f32 = 260.0;
pub const COLUMN_GAP: f32 = 16.0;
pub const COLUMN_STRIDE: f32 = COLUMN_WIDTH + COLUMN_GAP;
pub const PADDING_X: f32 = 8.0;
pub const PADDING_Y: f32 = 6.0;
/// A compact card's default rows and the cap on remembered heights.
pub const CARD_DEFAULT_ROWS: usize = 6;
/// `LIST_CARD_FADE`: a card edge with content scrolled past it fades out
/// over this many pixels.
pub const CARD_FADE: f32 = 28.0;
pub const CARD_ROWS_CAP: usize = 500;
/// Slots an open folder needs left in its column to open in place (#1365).
pub const SPRING_CARD_FIT: usize = 3;
/// Classic List: the default auto-column width and its bounds.
pub const CLASSIC_MAX_WIDTH_DEFAULT: f32 = 250.0;

/// Rows per column for a scrollport `height` of `slot`-tall slots (at
/// least 4).
pub fn rows_for_height(height: f32, slot: f32) -> usize {
    if !height.is_finite() || slot.is_nan() || slot <= 0.0 {
        return 4;
    }
    ((height / slot).floor().max(0.0) as usize).max(4)
}

/// Whether a scrollport `height` holds fewer than the 4-row floor
/// (`use-list-columns` `short`): the flow then scrolls vertically too, so
/// its lower slots stay reachable (`.list-scroller.short`).
pub fn is_short(height: f32, slot: f32) -> bool {
    height.is_finite() && slot > 0.0 && height < slot * 4.0
}

/// The vertical offset that shows slot `row` in a short scrollport of
/// `view` design pixels currently scrolled to `current` (`Nearest`).
pub fn short_reveal_top(row: usize, view: f32, current: f32, slot: f32) -> f32 {
    let top = PADDING_Y + row as f32 * slot;
    if top < current {
        (top - PADDING_Y).max(0.0)
    } else if top + slot > current + view {
        (top + slot - view).max(0.0)
    } else {
        current
    }
}

/// The sideways offset that shows `column` in a `view`-wide scrollport
/// scrolled to `current` (`use-list-columns` `columnTarget`): a column left
/// of the view, or any column in a view narrower than one, aligns its
/// leading edge; one past the right edge aligns its trailing edge; else
/// the offset stays.
pub fn column_reveal_left(column: usize, view: f32, current: f32) -> f32 {
    let start = PADDING_X + column as f32 * COLUMN_STRIDE;
    let end = start + COLUMN_WIDTH;
    if view < COLUMN_WIDTH || start < current + PADDING_X {
        start - PADDING_X
    } else if end > current + view - PADDING_X {
        end - view + PADDING_X
    } else {
        current
    }
}

/// A wheel event in DOM terms: positive is down/right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    pub dx: f32,
    pub dy: f32,
    /// `deltaMode`: lines (one slot each) rather than pixels.
    pub lines: bool,
    pub ctrl: bool,
}

/// What a wheel step does to the flow's sideways offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelStep {
    /// The flow takes the event (otherwise native scrolling or zoom does).
    pub consume: bool,
    /// Pixels to add to the sideways offset.
    pub apply: f32,
    /// The sub-pixel remainder kept for the next event.
    pub carry: f32,
}

const WHEEL_PASS: WheelStep = WheelStep {
    consume: false,
    apply: 0.0,
    carry: 0.0,
};

/// `listWheelStep`: a vertical-dominant wheel scrolls the flow sideways in
/// whole pixels, the sub-pixel remainder carried symmetrically (a carry
/// against the new direction is dropped). Horizontal-dominant gestures,
/// Ctrl-wheel and input that cannot move the flow (at its start or end)
/// pass. Line deltas count one slot (`slot`) each.
pub fn wheel_step(wheel: Wheel, carry: f32, scroll_left: f32, max: f32, slot: f32) -> WheelStep {
    if wheel.ctrl || wheel.dx.abs() >= wheel.dy.abs() {
        return WHEEL_PASS;
    }
    let delta = wheel.dy * if wheel.lines { slot } else { 1.0 };
    if !delta.is_finite() || delta == 0.0 {
        return WHEEL_PASS;
    }
    if (delta < 0.0 && scroll_left <= 0.0) || (delta > 0.0 && scroll_left >= max) {
        return WHEEL_PASS;
    }
    let carry = if carry.is_finite() && carry * delta >= 0.0 {
        carry
    } else {
        0.0
    };
    let total = carry + delta;
    let apply = total.trunc() + 0.0; // normalises -0
    WheelStep {
        consume: true,
        apply,
        carry: total - apply,
    }
}

/// Whole columns a page key moves.
pub fn page_columns(width: f32) -> usize {
    let w = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    (((w + COLUMN_GAP) / COLUMN_STRIDE).floor() as usize).max(1)
}

/// Classic List columns (`effectiveListColumns`): the fixed count, or as
/// many `max_width` columns as fit, 1..=6.
pub fn classic_columns(fixed: usize, content_width: f32, max_width: f32) -> usize {
    if fixed > 0 {
        return fixed.min(6);
    }
    if content_width.is_nan() || content_width <= 0.0 || max_width.is_nan() || max_width <= 0.0 {
        return 1;
    }
    ((content_width / max_width).floor() as usize).clamp(1, 6)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotSpec {
    pub slots: usize,
    pub card: bool,
    /// Keep the place while `fit` slots are left, shrinking to them;
    /// otherwise start the next column.
    pub fit: Option<usize>,
    /// An item that `fit` moved to the next column ends that column too, so
    /// the rows below it stay empty (a spring card, #1242).
    pub alone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub index: usize,
    pub column: usize,
    pub row: usize,
    pub slots: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowLayout {
    pub rows: usize,
    pub columns: Vec<Vec<Placement>>,
    pub by_index: Vec<Placement>,
}

impl FlowLayout {
    /// The item occupying slot (`column`, `row`).
    pub fn at_slot(&self, column: usize, row: usize) -> Option<Placement> {
        if row >= self.rows {
            return None;
        }
        let spans = self.columns.get(column)?;
        let i = spans.partition_point(|s| s.row + s.slots <= row);
        spans.get(i).filter(|s| s.row <= row).copied()
    }
}

/// An incremental column flow (`columnFlowCursor`).
pub struct FlowCursor {
    rows: usize,
    column: usize,
    row: usize,
    layout: FlowLayout,
}

impl FlowCursor {
    pub fn new(rows: usize) -> Self {
        let rows = rows.max(4);
        Self {
            rows,
            column: 0,
            row: 0,
            layout: FlowLayout {
                rows,
                columns: Vec::new(),
                by_index: Vec::new(),
            },
        }
    }

    pub fn place(&mut self, spec: SlotSpec) -> Placement {
        let r = self.rows;
        let mut slots = spec.slots.clamp(1, r);
        if !spec.card {
            slots = 1;
        }
        let mut alone = false;
        match spec.fit.filter(|f| *f >= 1) {
            Some(fit) => {
                if self.row > 0 && r - self.row < fit {
                    self.column += 1;
                    self.row = 0;
                    alone = spec.alone;
                }
                slots = slots.min(r - self.row);
            }
            None => {
                if self.row + slots > r {
                    self.column += 1;
                    self.row = 0;
                }
            }
        }
        let placement = Placement {
            index: self.layout.by_index.len(),
            column: self.column,
            row: self.row,
            slots,
        };
        while self.layout.columns.len() <= self.column {
            self.layout.columns.push(Vec::new());
        }
        self.layout.columns[self.column].push(placement);
        self.layout.by_index.push(placement);
        self.row += slots;
        if self.row == r || alone {
            self.column += 1;
            self.row = 0;
        }
        placement
    }

    pub fn finish(self) -> FlowLayout {
        self.layout
    }
}

/// A folder's List stage (#1365): the compact card is the absence of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListStage {
    Spill,
    Full,
}

/// Where "+N more" leads: a card spills, a spill flows in full.
pub fn more_expansion(stage: Option<ListStage>) -> ListStage {
    match stage {
        None => ListStage::Spill,
        Some(_) => ListStage::Full,
    }
}

/// Session List presentation per pane: stages and card heights. Stages are
/// forgotten whenever their folder closes; heights persist (bounded).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListPeekMemory {
    stages: HashMap<String, ListStage>,
    heights: Vec<(String, usize)>,
}

impl ListPeekMemory {
    pub fn stage(&self, path: &str) -> Option<ListStage> {
        self.stages.get(path).copied()
    }

    pub fn set_stage(&mut self, path: &str, stage: Option<ListStage>) {
        match stage {
            Some(s) => {
                self.stages.insert(path.to_string(), s);
            }
            None => {
                self.stages.remove(path);
            }
        }
    }

    /// Keeps stages only for folders still open (`rememberWhileExpanded`).
    pub fn retain_open(&mut self, open: impl Fn(&str) -> bool) {
        self.stages.retain(|p, _| open(p));
    }

    pub fn forget(&mut self, path: &str) {
        self.stages.remove(path);
    }

    pub fn preferred_rows(&self, path: &str) -> Option<usize> {
        self.heights
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, r)| *r)
    }

    /// `rememberCardRows`: most recently set last, bounded.
    pub fn remember_rows(&mut self, path: &str, rows: usize) {
        self.heights.retain(|(p, _)| p != path);
        if rows >= 1 {
            self.heights.push((path.to_string(), rows));
        }
        while self.heights.len() > CARD_ROWS_CAP {
            self.heights.remove(0);
        }
    }

    pub fn spill_paths(&self) -> HashSet<String> {
        self.paths_in(ListStage::Spill)
    }

    pub fn full_paths(&self) -> HashSet<String> {
        self.paths_in(ListStage::Full)
    }

    fn paths_in(&self, stage: ListStage) -> HashSet<String> {
        self.stages
            .iter()
            .filter(|(_, s)| **s == stage)
            .map(|(p, _)| p.clone())
            .collect()
    }
}

/// At most 70% of a column.
pub fn card_max_rows(r: usize) -> usize {
    ((0.7 * r as f32).floor() as usize).max(1)
}

/// `cardVisibleRows`: min(content, clamp(preferred, 1, 0.7R)).
pub fn card_visible_rows(content: usize, preferred: usize, r: usize) -> usize {
    content.min(preferred.clamp(1, card_max_rows(r)))
}

/// Slots a spill may take, its "+N more" included: the rest of its
/// header's column plus the next column.
pub fn spill_cap(r: usize, header_row: usize) -> usize {
    2 * r - 1 - header_row.min(r - 1)
}

/// `(shown, hidden)` rows of a spilled group cut at `cap` slots.
pub fn spill_cut(content: usize, cap: usize) -> (usize, usize) {
    let slots = cap.max(1);
    if content <= slots {
        (content, 0)
    } else {
        (slots - 1, content - (slots - 1))
    }
}

/// What a top-level item shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    /// The inline create row.
    Create,
    /// An entry (index into the tree's entries).
    Entry(usize),
    /// A Loading/Empty/Error row (index into the peek rows).
    State(usize),
    /// A spill's final "+N more" slot (#1365).
    More {
        path: String,
        count: usize,
        /// Peek row of the first hidden row.
        row: usize,
    },
}

/// An open folder's compact card: its rows `[start, end)` of the peek rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub visible_rows: usize,
}

impl Card {
    pub fn content(&self) -> usize {
        self.end - self.start
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopItem {
    pub kind: ItemKind,
    pub card: Option<Card>,
    /// Header of an open folder (any stage): it keeps its place (#1365).
    pub open_header: bool,
}

/// The List model shared by rendering, reveal and keyboard moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListModel {
    pub layout: FlowLayout,
    pub items: Vec<TopItem>,
    /// Entry → item owning its slot, or `None` for a row a spill hides.
    pub entry_item: Vec<Option<usize>>,
    /// Entry → offset within its card, or `None` for an ordinary slot.
    pub entry_offset: Vec<Option<usize>>,
    /// Peek row → entry index.
    pub row_entry: Vec<Option<usize>>,
}

struct FlowGroup {
    path: String,
    header: usize,
    start: usize,
    end: usize,
    start_row: usize,
    spill: bool,
}

/// `buildListStructure` + `sizeListModel`: top-level items in row order (an
/// open folder's rows become a card, or ordinary slots when spilled or in
/// full flow), flowed into `r` rows per column. `temporary`: the spring
/// peeks open (#1242); a card holding one that starts the next column ends
/// it too (`springCardFits`), so the row a drag holds stays put.
pub fn build_model<I>(
    rows: &PeekRows<I>,
    creating: bool,
    r: usize,
    memory: &ListPeekMemory,
    temporary: &[String],
) -> ListModel {
    let r = r.max(4);
    let entry_count = rows.entry_count();
    let mut entry_item: Vec<Option<usize>> = vec![None; entry_count];
    let mut entry_offset: Vec<Option<usize>> = vec![None; entry_count];
    let row_entry: Vec<Option<usize>> = rows
        .rows
        .iter()
        .map(|row| match row {
            PeekRow::Entry { entry, .. } => Some(*entry),
            PeekRow::LineageGroup { .. } | PeekRow::State { .. } => None,
        })
        .collect();
    let groups: HashMap<&str, (usize, usize)> = rows
        .groups
        .iter()
        .filter(|g| g.depth == 0)
        .map(|g| (g.path.as_str(), (g.start_row, g.end_row)))
        .collect();
    let spills = memory.spill_paths();
    let fulls = memory.full_paths();
    let mut items: Vec<TopItem> = Vec::new();
    let mut flows: Vec<FlowGroup> = Vec::new();
    if creating {
        items.push(TopItem {
            kind: ItemKind::Create,
            card: None,
            open_header: false,
        });
    }
    let mut i = 0;
    while i < rows.rows.len() {
        match &rows.rows[i] {
            PeekRow::LineageGroup { .. } | PeekRow::State { .. } => {
                items.push(TopItem {
                    kind: ItemKind::State(i),
                    card: None,
                    open_header: false,
                });
                i += 1;
            }
            PeekRow::Entry {
                entry,
                depth,
                expanded,
                path,
                ..
            } => {
                let item_index = items.len();
                entry_item[*entry] = Some(item_index);
                let group = (*depth == 0 && *expanded)
                    .then(|| groups.get(path.as_str()).copied())
                    .flatten()
                    .filter(|(start, _)| *start == i + 1);
                let Some((start, end)) = group else {
                    items.push(TopItem {
                        kind: ItemKind::Entry(*entry),
                        card: None,
                        open_header: *depth == 0 && *expanded,
                    });
                    i += 1;
                    continue;
                };
                let end = end.min(rows.rows.len()).max(start);
                let flowing = fulls.contains(path) || spills.contains(path);
                if flowing {
                    items.push(TopItem {
                        kind: ItemKind::Entry(*entry),
                        card: None,
                        open_header: true,
                    });
                    let first_child = items.len();
                    for (row, peek_row) in rows.rows.iter().enumerate().take(end).skip(start) {
                        match peek_row {
                            PeekRow::Entry { entry: e, .. } => {
                                entry_item[*e] = Some(items.len());
                                items.push(TopItem {
                                    kind: ItemKind::Entry(*e),
                                    card: None,
                                    open_header: false,
                                });
                            }
                            PeekRow::LineageGroup { .. } | PeekRow::State { .. } => {
                                items.push(TopItem {
                                    kind: ItemKind::State(row),
                                    card: None,
                                    open_header: false,
                                })
                            }
                        }
                    }
                    flows.push(FlowGroup {
                        path: path.clone(),
                        header: item_index,
                        start: first_child,
                        end: items.len(),
                        start_row: start,
                        spill: spills.contains(path) && !fulls.contains(path),
                    });
                    i = end;
                    continue;
                }
                for (offset, row) in (start..end).enumerate() {
                    if let Some(e) = row_entry[row] {
                        entry_item[e] = Some(item_index);
                        entry_offset[e] = Some(offset);
                    }
                }
                let content = end - start;
                let preferred = memory.preferred_rows(path).unwrap_or(CARD_DEFAULT_ROWS);
                items.push(TopItem {
                    kind: ItemKind::Entry(*entry),
                    card: Some(Card {
                        path: path.clone(),
                        start,
                        end,
                        visible_rows: card_visible_rows(content, preferred, r),
                    }),
                    open_header: true,
                });
                i = end;
            }
        }
    }
    let spec_of = |item: &TopItem| match &item.card {
        Some(card) => SlotSpec {
            slots: 1 + card.visible_rows,
            card: true,
            fit: Some(SPRING_CARD_FIT),
            alone: temporary.contains(&card.path),
        },
        None => SlotSpec {
            slots: 1,
            card: false,
            fit: item.open_header.then_some(SPRING_CARD_FIT),
            alone: false,
        },
    };
    // Cut spills while flowing: a header's row decides its cap.
    let mut cursor = FlowCursor::new(r);
    let mut out: Vec<TopItem> = Vec::with_capacity(items.len());
    let mut moved: Vec<Option<usize>> = vec![None; items.len()];
    let spill_at: HashMap<usize, &FlowGroup> = flows
        .iter()
        .filter(|f| f.spill)
        .map(|f| (f.header, f))
        .collect();
    let mut index = 0;
    while index < items.len() {
        let item = items[index].clone();
        let placement = cursor.place(spec_of(&item));
        moved[index] = Some(out.len());
        out.push(item);
        let Some(spill) = spill_at.get(&index) else {
            index += 1;
            continue;
        };
        let (shown, hidden) = spill_cut(spill.end - spill.start, spill_cap(r, placement.row));
        for child in spill.start..spill.start + shown {
            cursor.place(spec_of(&items[child]));
            moved[child] = Some(out.len());
            out.push(items[child].clone());
        }
        if hidden > 0 {
            let more = TopItem {
                kind: ItemKind::More {
                    path: spill.path.clone(),
                    count: hidden,
                    row: spill.start_row + shown,
                },
                card: None,
                open_header: false,
            };
            cursor.place(spec_of(&more));
            out.push(more);
        }
        index = spill.end;
    }
    let mut layout = cursor.finish();
    // A shrunk card shows only the rows its placement holds.
    for (index, item) in out.iter_mut().enumerate() {
        if let Some(card) = &mut item.card {
            card.visible_rows = layout.by_index[index].slots - 1;
        }
    }
    let entry_item = entry_item
        .into_iter()
        .map(|old| old.and_then(|o| moved[o]))
        .collect();
    layout.rows = r;
    ListModel {
        layout,
        items: out,
        entry_item,
        entry_offset,
        row_entry,
    }
}

/// The scroll range of a card's content.
/// A transparent region of the flow (design px from the first slot's
/// top-left, before `PADDING_X`/`PADDING_Y`) that counts as inside
/// temporary peek `path` (`ListSpringBridge`).
#[derive(Debug, Clone, PartialEq)]
pub struct SpringBridge {
    pub path: String,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// `springWrapBridges`: for each temporary card that started the next
/// column, its folder's vacated rows and the column gap beside them, the
/// rows below the card in its new column, and the gap channel up to the
/// card, so the wrap never closes the peek under a pointer still on the
/// folder's old slot. The band spans both columns, so revealing the card
/// leaves the pointer inside it or on the card.
pub fn spring_wrap_bridges(
    model: &ListModel,
    temporary: &[String],
    slot: f32,
) -> Vec<SpringBridge> {
    let r = model.layout.rows;
    let mut bridges = Vec::new();
    for (index, item) in model.items.iter().enumerate().skip(1) {
        let Some(card) = item.card.as_ref().filter(|c| temporary.contains(&c.path)) else {
            continue;
        };
        let placement = model.layout.by_index[index];
        let previous = model.layout.by_index[index - 1];
        let vacated = previous.row + previous.slots;
        if placement.row != 0 || previous.column + 1 != placement.column || vacated >= r {
            continue;
        }
        let x = previous.column as f32 * COLUMN_STRIDE;
        let below = vacated.max(placement.slots);
        let bridge = |left: f32, top: usize, width: f32, rows: usize| SpringBridge {
            path: card.path.clone(),
            left,
            top: top as f32 * slot,
            width,
            height: rows as f32 * slot,
        };
        bridges.push(bridge(x, vacated, COLUMN_STRIDE, r - vacated));
        if below < r {
            bridges.push(bridge(x + COLUMN_STRIDE, below, COLUMN_WIDTH, r - below));
        }
        bridges.push(bridge(x + COLUMN_WIDTH, 0, COLUMN_GAP, vacated));
    }
    bridges
}

/// `springCardWrapped`: whether temporary card `path` started the next
/// column (and so is revealed).
pub fn spring_card_wrapped(bridges: &[SpringBridge], path: &str) -> bool {
    bridges.iter().any(|b| b.path == path)
}

fn scroll_range(content: usize, visible: usize, scroll_top: f32, slot: f32) -> (f32, f32) {
    let max = (content.saturating_sub(visible)) as f32 * slot;
    let top = if scroll_top.is_finite() {
        scroll_top.clamp(0.0, max)
    } else {
        0.0
    };
    (max, top)
}

/// `cardMoreCount`: content rows whose centre lies below the visible area.
pub fn card_more_count(content: usize, visible: usize, scroll_top: f32, slot: f32) -> usize {
    let (max, top) = scroll_range(content, visible, scroll_top, slot);
    if max - top <= 1.0 {
        return 0;
    }
    let bottom = top + visible as f32 * slot;
    let first_below = (bottom / slot - 0.5).floor() as usize + 1;
    content.saturating_sub(first_below)
}

/// `cardFades`: which edges have content scrolled out of view.
pub fn card_fades(content: usize, visible: usize, scroll_top: f32, slot: f32) -> (bool, bool) {
    let (max, top) = scroll_range(content, visible, scroll_top, slot);
    (top > 1.0, max - top > 1.0)
}

/// `cardRevealTop`: the scroll that shows content row `offset`, moving
/// minimally.
pub fn card_reveal_top(offset: usize, visible: usize, scroll_top: f32, slot: f32) -> f32 {
    let top = offset as f32 * slot;
    let view = visible as f32 * slot;
    let current = if scroll_top.is_finite() {
        scroll_top.max(0.0)
    } else {
        0.0
    };
    if top < current {
        top
    } else if top + slot > current + view {
        (top + slot - view).max(0.0)
    } else {
        current
    }
}

/// `cardWheelConsumes`: a vertical wheel scrolls the card until its range
/// end; then the List scrolls sideways.
pub fn card_wheel_consumes(dx: f32, dy: f32, ctrl: bool, scroll_top: f32, max_scroll: f32) -> bool {
    if ctrl || !dy.is_finite() || dy == 0.0 || dx.abs() >= dy.abs() {
        return false;
    }
    if dy < 0.0 {
        scroll_top > 0.5
    } else {
        max_scroll - scroll_top > 0.5
    }
}

/// A grip's separator key (`gripKeyRows`, `gripKeyHeight`): the WAI
/// movable-separator keys of the List card and Tiles panel grips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GripKey {
    Up,
    Down,
    Home,
    End,
}

impl GripKey {
    /// GPUI's key name, or `None` for a key the grip leaves alone.
    pub fn from_key(key: &str) -> Option<GripKey> {
        match key {
            "up" => Some(GripKey::Up),
            "down" => Some(GripKey::Down),
            "home" => Some(GripKey::Home),
            "end" => Some(GripKey::End),
            _ => None,
        }
    }
}

/// `gripKeyRows`: one row per arrow, Home the minimum (one row), End the
/// most the card may show (its content, 0.7R and the rows left below the
/// header in its column, `limit`).
pub fn grip_key_rows(key: GripKey, rows: usize, content: usize, r: usize, limit: usize) -> usize {
    let within = |rows: usize| rows.min(limit.max(1));
    match key {
        GripKey::Up => within(card_visible_rows(content, rows.saturating_sub(1), r)),
        GripKey::Down => within(card_visible_rows(content, rows + 1, r)),
        GripKey::Home => card_visible_rows(content, 1, r),
        GripKey::End => within(card_visible_rows(content, usize::MAX, r)),
    }
}

/// Grip drag: start rows plus pointer travel in whole rows, within the rows
/// left below the header in its column (`limit`).
pub fn grip_rows(
    start_rows: usize,
    delta: f32,
    content: usize,
    r: usize,
    limit: usize,
    slot: f32,
) -> usize {
    let wanted = (start_rows as f32 + if delta.is_finite() { delta } else { 0.0 } / slot).round();
    let rows = card_visible_rows(content, wanted.max(1.0) as usize, r);
    rows.min(limit.max(1))
}

/// A cursor or keyboard move in the column-flow List.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMove {
    Handled,
    Focus {
        index: usize,
        extend: bool,
        preserve: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKey {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
}

fn visual_row(
    model: &ListModel,
    entry: usize,
    slot_h: f32,
    scroll_of: &dyn Fn(&str) -> f32,
) -> Option<usize> {
    let item = model.entry_item[entry]?;
    let placement = model.layout.by_index[item];
    let (Some(card), Some(offset)) = (&model.items[item].card, model.entry_offset[entry]) else {
        return Some(placement.row);
    };
    let slot = ((offset as f32 * slot_h - scroll_of(&card.path) + slot_h / 2.0) / slot_h).floor();
    let slot = (slot.max(0.0) as usize).min(card.visible_rows.saturating_sub(1));
    Some(placement.row + 1 + slot)
}

fn entry_at_slot(
    model: &ListModel,
    column: usize,
    row: usize,
    slot: f32,
    scroll_of: &dyn Fn(&str) -> f32,
) -> Option<usize> {
    let spans = model.layout.columns.get(column)?;
    let last = spans.last()?;
    let clamped = row.min(last.row + last.slots - 1);
    let owner = model.layout.at_slot(column, clamped).unwrap_or(*last);
    let item = &model.items[owner.index];
    let ItemKind::Entry(entry) = item.kind else {
        // Status and creation rows hold a slot but are not selectable.
        return spans
            .iter()
            .filter_map(|s| match model.items[s.index].kind {
                ItemKind::Entry(e) => Some((s.row.abs_diff(clamped), e)),
                _ => None,
            })
            .min_by_key(|(d, _)| *d)
            .map(|(_, e)| e);
    };
    let Some(card) = &item.card else {
        return Some(entry);
    };
    if clamped == owner.row || card.visible_rows == 0 {
        return Some(entry);
    }
    let content = card.content();
    let k = (((clamped - owner.row - 1) as f32 * slot + slot / 2.0 + scroll_of(&card.path)) / slot)
        .floor()
        .max(0.0) as usize;
    let k = k.min(content.saturating_sub(1)) as isize;
    for d in 0..content as isize {
        for candidate in [k - d, k + d] {
            if candidate >= 0 && (candidate as usize) < content {
                if let Some(e) = model.row_entry[card.start + candidate as usize] {
                    return Some(e);
                }
            }
        }
    }
    Some(entry)
}

/// `resolveListMove`: Up/Down step through a column's entries (a card's
/// rows included) and stop at its ends; Left/Right/Page keys keep the
/// on-screen row in another column; Home/End select the first/last shown.
#[allow(clippy::too_many_arguments)]
pub fn resolve_move(
    key: ListKey,
    shift: bool,
    ctrl: bool,
    model: &ListModel,
    cursor: Option<usize>,
    width: f32,
    slot: f32,
    scroll_of: &dyn Fn(&str) -> f32,
) -> Option<ListMove> {
    let count = model.entry_item.len();
    if count == 0 {
        return Some(ListMove::Handled);
    }
    let column_of = |e: usize| model.entry_item[e].map(|i| model.layout.by_index[i].column);
    let focus = |index: usize, arrow: bool| ListMove::Focus {
        index,
        extend: shift,
        preserve: !shift && ctrl && arrow,
    };
    let target = match (key, cursor) {
        (ListKey::Home, _) => 0,
        (ListKey::End, _) => {
            let mut t = count - 1;
            while t > 0 && model.entry_item[t].is_none() {
                t -= 1;
            }
            t
        }
        (_, None) => 0,
        (_, Some(c)) if c >= count => return None,
        (_, Some(c)) => {
            let Some(column) = column_of(c) else {
                // A cursor a spill hid resumes on the nearest row before it.
                let mut shown = c;
                while shown > 0 && model.entry_item[shown].is_none() {
                    shown -= 1;
                }
                return model.entry_item[shown].map(|_| focus(shown, false));
            };
            match key {
                ListKey::Up | ListKey::Down => {
                    let t = if key == ListKey::Down {
                        c + 1
                    } else {
                        match c.checked_sub(1) {
                            Some(t) => t,
                            None => return Some(ListMove::Handled),
                        }
                    };
                    if t >= count || column_of(t) != Some(column) {
                        return Some(ListMove::Handled);
                    }
                    t
                }
                _ => {
                    let forward = matches!(key, ListKey::Right | ListKey::PageDown);
                    let distance = if matches!(key, ListKey::Left | ListKey::Right) {
                        1
                    } else {
                        page_columns(width)
                    };
                    let last = model.layout.columns.len().saturating_sub(1);
                    let next = if forward {
                        (column + distance).min(last)
                    } else {
                        column.saturating_sub(distance)
                    };
                    if next == column {
                        return Some(ListMove::Handled);
                    }
                    let row = visual_row(model, c, slot, scroll_of).unwrap_or(0);
                    entry_at_slot(model, next, row, slot, scroll_of).unwrap_or(c)
                }
            }
        }
    };
    let endpoint = matches!(key, ListKey::Home | ListKey::End);
    if !endpoint && Some(target) == cursor {
        return Some(ListMove::Handled);
    }
    let arrow = matches!(
        key,
        ListKey::Up | ListKey::Down | ListKey::Left | ListKey::Right
    );
    Some(focus(target, arrow))
}

#[cfg(test)]
mod tests {

    #[test]
    fn grip_keys_step_one_row_and_jump_to_the_bounds() {
        use super::{grip_key_rows, GripKey};
        // R = 10: a card shows at most 7 rows; 50 rows of content.
        assert_eq!(grip_key_rows(GripKey::Down, 6, 50, 10, usize::MAX), 7);
        assert_eq!(
            grip_key_rows(GripKey::Down, 7, 50, 10, usize::MAX),
            7,
            "0.7R"
        );
        assert_eq!(grip_key_rows(GripKey::Up, 6, 50, 10, usize::MAX), 5);
        assert_eq!(
            grip_key_rows(GripKey::Up, 1, 50, 10, usize::MAX),
            1,
            "never 0"
        );
        assert_eq!(grip_key_rows(GripKey::Home, 6, 50, 10, usize::MAX), 1);
        assert_eq!(grip_key_rows(GripKey::End, 2, 50, 10, usize::MAX), 7);
        // Never more rows than the content, nor than the column has left.
        assert_eq!(grip_key_rows(GripKey::End, 2, 3, 10, usize::MAX), 3);
        assert_eq!(grip_key_rows(GripKey::End, 2, 50, 10, 5), 5);
        assert_eq!(grip_key_rows(GripKey::Down, 5, 50, 10, 5), 5);
        assert_eq!(GripKey::from_key("down"), Some(GripKey::Down));
        assert_eq!(GripKey::from_key("left"), None);
    }
    use super::*;
    use crate::domain::folder_peek::{flatten, Child, ExpandedPaths, Level, PeekCapability};

    #[test]
    fn a_revealed_column_aligns_the_nearer_edge_and_a_narrow_view_the_leading_one() {
        let view = 600.0;
        assert_eq!(column_reveal_left(0, view, 0.0), 0.0);
        assert_eq!(column_reveal_left(1, view, 0.0), 0.0, "already in view");
        let right = column_reveal_left(3, view, 0.0);
        assert_eq!(
            right,
            PADDING_X + 3.0 * COLUMN_STRIDE + COLUMN_WIDTH - view + PADDING_X
        );
        assert_eq!(
            column_reveal_left(1, view, right),
            COLUMN_STRIDE,
            "back left"
        );
        // Narrower than a column: always the leading edge, never the
        // trailing one, so repeated reveals in one column stay put.
        for current in [0.0, 37.0, 500.0] {
            assert_eq!(column_reveal_left(0, 200.0, current), 0.0);
            assert_eq!(column_reveal_left(2, 200.0, current), 2.0 * COLUMN_STRIDE);
        }
    }

    fn wheel(dx: f32, dy: f32) -> Wheel {
        Wheel {
            dx,
            dy,
            lines: false,
            ctrl: false,
        }
    }

    /// `list-column-flow.spec` "wheel maps vertical input once, normalizes
    /// units, and leaves horizontal gestures and Ctrl to the browser".
    #[test]
    fn wheel_maps_vertical_input_and_passes_the_rest() {
        let at = |w: Wheel| wheel_step(w, 0.0, 1000.0, 5000.0, SLOT);
        assert_eq!(
            at(wheel(0.0, 100.0)),
            WheelStep {
                consume: true,
                apply: 100.0,
                carry: 0.0
            }
        );
        assert!(!at(wheel(80.0, 20.0)).consume, "horizontal-dominant");
        assert!(!at(wheel(50.0, 50.0)).consume, "a tie is horizontal");
        assert_eq!(at(wheel(10.0, -90.0)).apply, -90.0);
        let lines = Wheel {
            lines: true,
            ..wheel(0.0, 2.0)
        };
        assert_eq!(at(lines).apply, 60.0, "a line is one slot");
        let ctrl = Wheel {
            ctrl: true,
            ..wheel(0.0, 100.0)
        };
        assert!(!at(ctrl).consume, "Ctrl-wheel is zoom");
        // Nothing to move at the ends: the event passes on.
        assert!(!wheel_step(wheel(0.0, -10.0), 0.0, 0.0, 5000.0, SLOT).consume);
        assert!(!wheel_step(wheel(0.0, 10.0), 0.0, 5000.0, 5000.0, SLOT).consume);
        assert!(!at(wheel(0.0, 0.0)).consume);
        assert!(!at(wheel(0.0, f32::NAN)).consume);
        assert!(!at(wheel(0.0, f32::INFINITY)).consume);
    }

    /// "fractional wheel deltas scroll symmetrically in both directions".
    #[test]
    fn fractional_wheel_deltas_carry_symmetrically() {
        for d in [0.4_f32, 0.7, 1.5] {
            let run = |delta: f32| {
                let (mut moved, mut carry) = (0.0, 0.0);
                for _ in 0..20 {
                    let step = wheel_step(wheel(0.0, delta), carry, 1000.0, 5000.0, SLOT);
                    assert_eq!(step.apply.fract(), 0.0, "whole pixels");
                    moved += step.apply;
                    carry = step.carry;
                }
                moved
            };
            let down = run(d);
            assert!((down - 20.0 * d).abs() <= 1.01, "{d}: {down}");
            assert_eq!(run(-d), -down, "{d}: symmetric");
        }
        // A carry against the new direction is dropped.
        assert_eq!(
            wheel_step(wheel(0.0, -0.4), 0.9, 1000.0, 5000.0, SLOT).carry,
            -0.4
        );
    }

    /// `use-list-columns` `short`: under four slots of height the flow
    /// scrolls vertically too, and a reveal brings a lower slot into view.
    #[test]
    fn a_short_scrollport_reveals_its_lower_slots() {
        assert!(is_short(75.0, SLOT));
        assert!(!is_short(120.0, SLOT));
        assert!(!is_short(f32::NAN, SLOT));
        assert!(!is_short(75.0, 0.0));
        // 75px shows slots 0-1 and half of 2; row 3 scrolls in.
        let top = short_reveal_top(3, 75.0, 0.0, SLOT);
        assert!(top > 0.0);
        assert!(PADDING_Y + 3.0 * SLOT + SLOT <= top + 75.0);
        assert_eq!(short_reveal_top(1, 75.0, 0.0, SLOT), 0.0, "already shown");
        assert_eq!(short_reveal_top(0, 75.0, top, SLOT), 0.0, "back to the top");
    }

    fn rows(top: usize, open: &[(usize, usize)]) -> PeekRows<()> {
        // `top` root files f0.., where (i, n) opens folder i with n children.
        let mut children = Vec::new();
        let mut expanded = ExpandedPaths::default();
        let mut listings = HashMap::new();
        for i in 0..top {
            let path = format!("/r/{i:03}");
            if let Some((_, n)) = open.iter().find(|(at, _)| *at == i) {
                expanded.toggle(&path);
                listings.insert(
                    path.clone(),
                    Level::Loaded(
                        (0..*n)
                            .map(|k| Child {
                                item: (),
                                path: format!("{path}/{k:03}"),
                                is_dir: false,
                            })
                            .collect(),
                    ),
                );
                children.push(Child {
                    item: (),
                    path,
                    is_dir: true,
                });
            } else {
                children.push(Child {
                    item: (),
                    path,
                    is_dir: false,
                });
            }
        }
        flatten(
            "/r",
            children,
            &expanded,
            PeekCapability::Tree,
            false,
            |p| listings.get(p).cloned(),
        )
    }

    fn header_of(model: &ListModel, path: &str) -> Placement {
        let i = model
            .items
            .iter()
            .position(|it| {
                it.card.as_ref().is_some_and(|c| c.path == path)
                    || it.open_header && matches!(it.kind, ItemKind::Entry(_)) && it.card.is_none()
            })
            .expect("header");
        model.layout.by_index[i]
    }

    #[test]
    fn plain_items_flow_down_then_across() {
        let model = build_model(&rows(10, &[]), false, 4, &ListPeekMemory::default(), &[]);
        let at: Vec<(usize, usize)> = model
            .layout
            .by_index
            .iter()
            .map(|p| (p.column, p.row))
            .collect();
        assert_eq!(at[..6], [(0, 0), (0, 1), (0, 2), (0, 3), (1, 0), (1, 1)]);
        assert_eq!(model.layout.columns.len(), 3);
        assert_eq!(model.layout.at_slot(1, 1).map(|p| p.index), Some(5));
    }

    #[test]
    fn an_open_folder_is_a_card_with_default_rows_capped_at_seventy_percent() {
        let model = build_model(
            &rows(3, &[(0, 20)]),
            false,
            10,
            &ListPeekMemory::default(),
            &[],
        );
        let card = model.items[0].card.clone().expect("card");
        assert_eq!(card.visible_rows, CARD_DEFAULT_ROWS);
        assert_eq!(model.layout.by_index[0].slots, 1 + CARD_DEFAULT_ROWS);
        // Later items shift by the card's rows.
        assert_eq!(
            (
                model.layout.by_index[1].column,
                model.layout.by_index[1].row
            ),
            (0, 7)
        );
        // Every child entry belongs to the card, at its offset.
        assert_eq!(model.entry_item[1], Some(0));
        assert_eq!(model.entry_offset[5], Some(4));
        let mut memory = ListPeekMemory::default();
        memory.remember_rows("/r/000", 99);
        let tall = build_model(&rows(3, &[(0, 20)]), false, 10, &memory, &[]);
        assert_eq!(tall.items[0].card.as_ref().unwrap().visible_rows, 7, "0.7R");
    }

    #[test]
    fn opening_never_moves_the_header_at_any_row_and_height() {
        // The no-move invariant (#1365) over every header row and several R.
        for r in [4, 5, 7, 10] {
            for before in 0..2 * r {
                let closed = build_model(
                    &rows(before + 2, &[]),
                    false,
                    r,
                    &ListPeekMemory::default(),
                    &[],
                );
                let open = rows(before + 2, &[(before, 12)]);
                let left = r - (before % r);
                for memory in [
                    ListPeekMemory::default(),
                    {
                        let mut m = ListPeekMemory::default();
                        m.set_stage(&format!("/r/{before:03}"), Some(ListStage::Spill));
                        m
                    },
                    {
                        let mut m = ListPeekMemory::default();
                        m.set_stage(&format!("/r/{before:03}"), Some(ListStage::Full));
                        m
                    },
                ] {
                    let model = build_model(&open, false, r, &memory, &[]);
                    let header = header_of(&model, &format!("/r/{before:03}"));
                    let was = closed.layout.by_index[before];
                    if left >= SPRING_CARD_FIT {
                        assert_eq!(
                            (header.column, header.row),
                            (was.column, was.row),
                            "r={r} before={before}"
                        );
                    } else {
                        assert_eq!(
                            (header.column, header.row),
                            (was.column + 1, 0),
                            "r={r} before={before}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn spill_takes_the_column_and_the_next_then_more() {
        let r = 5;
        let mut memory = ListPeekMemory::default();
        memory.set_stage("/r/000", Some(ListStage::Spill));
        let model = build_model(&rows(2, &[(0, 30)]), false, r, &memory, &[]);
        // Header at row 0: cap = 2R - 1 = 9 slots: 8 rows + "+N more".
        let more = model.items.iter().find_map(|it| match &it.kind {
            ItemKind::More { count, .. } => Some(*count),
            _ => None,
        });
        assert_eq!(more, Some(30 - 8));
        assert_eq!(
            model.entry_item[9], None,
            "spilled rows past the cut have no slot"
        );
        assert!(model.entry_item[8].is_some());
        // Items after the folder start a fresh column.
        let last = *model.layout.by_index.last().unwrap();
        assert_eq!((last.column, last.row), (2, 0));
        memory.set_stage("/r/000", Some(ListStage::Full));
        let full = build_model(&rows(2, &[(0, 30)]), false, r, &memory, &[]);
        assert!(full.entry_item.iter().all(Option::is_some));
        assert_eq!(more_expansion(None), ListStage::Spill);
        assert_eq!(more_expansion(Some(ListStage::Spill)), ListStage::Full);
    }

    #[test]
    fn stages_are_forgotten_when_their_folder_closes() {
        let mut memory = ListPeekMemory::default();
        memory.set_stage("/a", Some(ListStage::Full));
        memory.set_stage("/b", Some(ListStage::Spill));
        memory.remember_rows("/a", 3);
        memory.retain_open(|p| p == "/b");
        assert_eq!(memory.stage("/a"), None);
        assert_eq!(memory.stage("/b"), Some(ListStage::Spill));
        assert_eq!(
            memory.preferred_rows("/a"),
            Some(3),
            "heights outlive the stage"
        );
    }

    #[test]
    fn card_scroll_policies() {
        assert_eq!(card_more_count(10, 4, 0.0, SLOT), 6);
        assert_eq!(card_more_count(10, 4, 6.0 * SLOT, SLOT), 0);
        assert_eq!(card_more_count(3, 4, 0.0, SLOT), 0);
        assert_eq!(card_fades(10, 4, 0.0, SLOT), (false, true));
        assert_eq!(card_fades(10, 4, 90.0, SLOT), (true, true));
        assert_eq!(card_reveal_top(6, 4, 0.0, SLOT), 3.0 * SLOT);
        assert_eq!(card_reveal_top(1, 4, 90.0, SLOT), 30.0);
        assert!(card_wheel_consumes(0.0, 10.0, false, 0.0, 60.0));
        assert!(
            !card_wheel_consumes(0.0, 10.0, false, 60.0, 60.0),
            "range end passes on"
        );
        assert!(!card_wheel_consumes(0.0, -10.0, false, 0.0, 60.0));
        assert!(
            !card_wheel_consumes(0.0, 10.0, true, 0.0, 60.0),
            "ctrl zooms"
        );
        assert_eq!(grip_rows(4, 2.0 * SLOT, 20, 10, 9, SLOT), 6);
        assert_eq!(
            grip_rows(4, 50.0 * SLOT, 20, 10, 5, SLOT),
            5,
            "never past the column"
        );
        assert_eq!(grip_rows(4, -50.0 * SLOT, 20, 10, 9, SLOT), 1);
        assert_eq!(spill_cap(5, 4), 5);
        assert_eq!(spill_cut(4, 5), (4, 0));
        assert_eq!(classic_columns(2, 1000.0, 250.0), 2);
        assert_eq!(classic_columns(0, 1000.0, 250.0), 4);
        assert_eq!(classic_columns(0, 3000.0, 250.0), 6);
        assert_eq!(classic_columns(0, 0.0, 250.0), 1);
        assert_eq!(rows_for_height(f32::NAN, SLOT), 4);
        assert_eq!(rows_for_height(310.0, SLOT), 10);
    }

    /// Taller slots (row thumbnails, #1465) scale every card policy: the
    /// same pixel scroll is fewer rows, and a column holds fewer slots.
    #[test]
    fn card_policies_follow_the_slot_height() {
        let tall = 62.0;
        assert_eq!(rows_for_height(620.0, tall), 10);
        assert_eq!(rows_for_height(620.0, SLOT), 20);
        assert_eq!(
            rows_for_height(100.0, 0.0),
            4,
            "a zero slot is not a division"
        );
        assert_eq!(card_reveal_top(6, 4, 0.0, tall), 3.0 * tall);
        assert_eq!(card_more_count(10, 4, 2.0 * tall, tall), 4);
        assert_eq!(
            card_more_count(10, 4, 2.0 * tall, SLOT),
            2,
            "the same pixels are more 30px rows"
        );
        assert_eq!(grip_rows(4, 2.0 * tall, 20, 10, 9, tall), 6);
        assert_eq!(card_fades(10, 4, 6.0 * tall - 0.5, tall), (true, false));
    }

    #[test]
    fn keys_walk_a_card_and_stop_at_column_ends() {
        // R=6: card (0) shows 4 of 5 rows at rows 1..=4; file 1 at row 5.
        let mut memory = ListPeekMemory::default();
        memory.remember_rows("/r/000", 4);
        let model = build_model(&rows(4, &[(0, 5)]), false, 6, &memory, &[]);
        let none = |_: &str| 0.0;
        let mv =
            |key, cursor| resolve_move(key, false, false, &model, Some(cursor), 600.0, SLOT, &none);
        assert_eq!(
            mv(ListKey::Down, 0),
            Some(ListMove::Focus {
                index: 1,
                extend: false,
                preserve: false
            })
        );
        // Entries: 0 folder, 1..=5 children, 6 file, 7 file.
        assert_eq!(
            mv(ListKey::Down, 5),
            Some(ListMove::Focus {
                index: 6,
                extend: false,
                preserve: false
            })
        );
        assert_eq!(mv(ListKey::Down, 6), Some(ListMove::Handled), "column end");
        assert_eq!(mv(ListKey::Up, 0), Some(ListMove::Handled));
        // Right from the header lands on the next column's first row.
        assert_eq!(
            mv(ListKey::Right, 0),
            Some(ListMove::Focus {
                index: 7,
                extend: false,
                preserve: false
            })
        );
        assert_eq!(
            resolve_move(
                ListKey::End,
                true,
                false,
                &model,
                Some(0),
                600.0,
                SLOT,
                &none
            ),
            Some(ListMove::Focus {
                index: 8,
                extend: true,
                preserve: false
            })
        );
        assert_eq!(
            resolve_move(
                ListKey::Down,
                false,
                true,
                &model,
                Some(0),
                600.0,
                SLOT,
                &none
            ),
            Some(ListMove::Focus {
                index: 1,
                extend: false,
                preserve: true
            })
        );
        let empty = build_model(&rows(0, &[]), false, 6, &memory, &[]);
        assert_eq!(
            resolve_move(
                ListKey::Down,
                false,
                false,
                &empty,
                None,
                600.0,
                SLOT,
                &none
            ),
            Some(ListMove::Handled)
        );
    }

    /// `springCardFits` (R=4 in `folder-peek-spring-load.spec.ts`): a
    /// temporary card that starts the next column ends it, so the rows after
    /// it start the column after; the same card opened by the user lets
    /// them follow it.
    #[test]
    fn a_spring_card_that_starts_the_next_column_ends_it() {
        let tree = rows(7, &[(2, 2)]);
        let folder = "/r/002".to_string();
        let memory = ListPeekMemory::default();
        let user = build_model(&tree, false, 4, &memory, &[]);
        let spring = build_model(&tree, false, 4, &memory, std::slice::from_ref(&folder));
        let after = |m: &ListModel| {
            let p = m.layout.by_index[3];
            (p.column, p.row)
        };
        assert_eq!(header_of(&user, &folder), header_of(&spring, &folder));
        assert_eq!(
            (
                header_of(&spring, &folder).column,
                header_of(&spring, &folder).row
            ),
            (1, 0)
        );
        assert_eq!(after(&user), (1, 3), "a user card's column goes on");
        assert_eq!(after(&spring), (2, 0), "a spring card's column ends");
        // Its old slot (rows 2..4 of column 0 and the gap), the row below it
        // in column 1, and the gap channel up to it are bridges.
        let bridges = spring_wrap_bridges(&spring, std::slice::from_ref(&folder), SLOT);
        let rects: Vec<_> = bridges
            .iter()
            .map(|b| (b.left, b.top, b.width, b.height))
            .collect();
        assert_eq!(
            rects,
            [
                (0.0, 2.0 * SLOT, COLUMN_STRIDE, 2.0 * SLOT),
                (COLUMN_STRIDE, 3.0 * SLOT, COLUMN_WIDTH, SLOT),
                (COLUMN_WIDTH, 0.0, COLUMN_GAP, 2.0 * SLOT),
            ]
        );
        assert!(bridges.iter().all(|b| b.path == folder));
        assert!(spring_card_wrapped(&bridges, &folder));
        assert!(spring_wrap_bridges(&user, &[], SLOT).is_empty());
        assert!(!spring_card_wrapped(&[], &folder));
    }

    /// A temporary card with its header and two rows left in its column
    /// keeps its place, shrinking to them, and needs no bridge; slot
    /// heights scale the bridges.
    #[test]
    fn a_spring_card_with_room_keeps_its_place_and_shrinks() {
        let tree = rows(4, &[(1, 9)]);
        let folder = "/r/001".to_string();
        let open = std::slice::from_ref(&folder);
        let model = build_model(&tree, false, 4, &ListPeekMemory::default(), open);
        let header = header_of(&model, &folder);
        assert_eq!((header.column, header.row, header.slots), (0, 1, 3));
        let card = model.items[header.index].card.as_ref().unwrap();
        assert_eq!(card.visible_rows, 2, "shrunk to the rows left");
        assert!(spring_wrap_bridges(&model, open, SLOT).is_empty());
        // A card in a column's last row wraps; with 62px slots its bridges
        // are 62px rows.
        let last = build_model(
            &rows(5, &[(3, 2)]),
            false,
            4,
            &ListPeekMemory::default(),
            &["/r/003".into()],
        );
        let tall = spring_wrap_bridges(&last, &["/r/003".into()], 62.0);
        assert_eq!(tall.len(), 3);
        assert_eq!((tall[0].top, tall[0].height), (3.0 * 62.0, 62.0));
    }

    /// `alone` takes effect only for an item `fit` moved: a spring card at
    /// the top of a column, a user card holding a nested spring, an unknown
    /// or empty temporary list, and a malformed fit leave the flow as is.
    #[test]
    fn only_a_moved_spring_card_ends_its_column() {
        let mut cursor = FlowCursor::new(4);
        let spec = |slots, fit, alone| SlotSpec {
            slots,
            card: true,
            fit,
            alone,
        };
        assert_eq!(cursor.place(spec(2, Some(3), true)).row, 0);
        assert_eq!(
            cursor.place(spec(1, None, false)).row,
            2,
            "placed in place: no end"
        );
        let moved = cursor.place(spec(2, Some(3), true));
        assert_eq!((moved.column, moved.row), (1, 0));
        let next = cursor.place(spec(1, None, false));
        assert_eq!(
            (next.column, next.row),
            (2, 0),
            "a moved alone card ends it"
        );
        // Fit 0 is no fit: the card wraps whole and never ends a column.
        let mut cursor = FlowCursor::new(4);
        cursor.place(spec(1, None, false));
        cursor.place(spec(1, None, false));
        let whole = cursor.place(spec(3, Some(0), true));
        assert_eq!((whole.column, whole.row, whole.slots), (1, 0, 3));
        assert_eq!(cursor.place(spec(1, None, false)).column, 1);
        // A nested spring inside a user card: the card is not temporary.
        let tree = rows(7, &[(2, 2)]);
        let nested = build_model(
            &tree,
            false,
            4,
            &ListPeekMemory::default(),
            &["/r/002/000".into()],
        );
        let user = build_model(&tree, false, 4, &ListPeekMemory::default(), &[]);
        assert_eq!(nested, user);
        assert_eq!(
            build_model(
                &tree,
                false,
                4,
                &ListPeekMemory::default(),
                &["/nope".into()]
            ),
            user
        );
    }

    #[test]
    fn status_rows_take_slots_but_never_focus() {
        let mut expanded = ExpandedPaths::default();
        expanded.toggle("/r/a");
        let tree = flatten(
            "/r",
            vec![
                Child {
                    item: (),
                    path: "/r/a".into(),
                    is_dir: true,
                },
                Child {
                    item: (),
                    path: "/r/b".into(),
                    is_dir: false,
                },
            ],
            &expanded,
            PeekCapability::Tree,
            false,
            |_| Some(Level::Loaded(vec![])),
        );
        let model = build_model(&tree, true, 4, &ListPeekMemory::default(), &[]);
        assert_eq!(model.items[0].kind, ItemKind::Create);
        let card = model.items[1].card.clone().unwrap();
        assert_eq!((card.content(), card.visible_rows), (1, 1));
        let none = |_: &str| 0.0;
        assert_eq!(
            resolve_move(
                ListKey::Down,
                false,
                false,
                &model,
                Some(0),
                600.0,
                SLOT,
                &none
            ),
            Some(ListMove::Focus {
                index: 1,
                extend: false,
                preserve: false
            })
        );
    }
}
