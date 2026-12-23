//! The layout of a plugin file view's open groups (ADR 0035): the items of
//! every group open in one row of the pane's grid, placed in rows below that
//! row and joined to their parents by orthogonal connectors.
//!
//! Tiles sit in the slots of a lattice (rows by columns). Connectors run only
//! in the *channels* between rows and the *gutters* between columns (and the
//! margins), on tracks and lanes allocated per source. Three things hold by
//! construction, so nothing has to be searched for or repaired:
//!
//! - tiles never overlap;
//! - a connector never crosses a tile;
//! - connectors of different sources cross, but never run along each other.
//!
//! [`Memory`] keeps the slot of every item placed so far, hidden ones
//! included. Placement is therefore stable: showing more items fills free
//! slots or adds rows (rows below move down), hiding and showing a branch
//! brings back the same drawing, and no item changes its column. A new pane
//! width or tile size lays the groups out afresh.
//!
//! Lengths are design pixels. Pure: no toolkit types.

use std::collections::{HashMap, HashSet};

/// Between two columns: four lanes inside [`CLEARANCE`].
pub const GUTTER: f32 = 24.0;
/// Between a tile and a connector passing it.
const CLEARANCE: f32 = 6.0;
/// Between two lanes of a gutter.
const LANE: f32 = 4.0;
/// Between two tracks of a channel.
const TRACK: f32 = 6.0;
/// The margins, each side: room for the lanes of a few sources.
pub const MARGIN: f32 = 16.0;
/// Above the first track of a channel.
const CHANNEL_TOP: f32 = 8.0;
/// The straight run into a tile: a stem, then the arrowhead.
pub const APPROACH: f32 = 16.0;
pub const ARROW_LENGTH: f32 = 8.0;
pub const ARROW_WIDTH: f32 = 7.0;
/// Room for the dots where inputs meet.
const DOT_ROOM: f32 = 12.0;
const MIN_CHANNEL: f32 = 34.0;
/// Under the last row.
const BOTTOM: f32 = 14.0;
/// The least distance between two sources' vertical runs in a channel.
const VERTICAL: f32 = 5.0;

/// One shown item of an open group. Item 0 is the cover, which the grid
/// draws in its own row.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Stable across refreshes; unique in its group.
    pub key: String,
    /// Indices of the shown items it was made from.
    pub parents: Vec<usize>,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub key: String,
    /// The centre of the cover's cell.
    pub cover_x: f32,
    /// The cover tile's bottom edge, from the bottom of its grid row (so at
    /// most 0).
    pub cover_bottom: f32,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// The grid's width.
    pub width: f32,
    pub tile_width: f32,
    /// From a tile's top to the middle of its image, where a connector
    /// between neighbours in one row runs.
    pub image_middle: f32,
}

impl Metrics {
    /// How many items fit side by side.
    pub fn columns(&self) -> usize {
        let room = self.width - 2.0 * MARGIN + GUTTER;
        let n = room / (self.tile_width.max(1.0) + GUTTER);
        if n.is_finite() {
            (n.floor() as usize).clamp(1, 512)
        } else {
            1
        }
    }

    fn column_x(&self, column: usize) -> f32 {
        MARGIN + column as f32 * (self.tile_width + GUTTER)
    }

    fn column_centre(&self, column: usize) -> f32 {
        self.column_x(column) + self.tile_width / 2.0
    }
}

/// Where items were placed: by group, rows of slots holding item keys.
#[derive(Debug, Clone, Default)]
pub struct Memory {
    basis: Option<(usize, u32)>,
    groups: HashMap<String, Rows>,
}

type Rows = Vec<Vec<Option<String>>>;

impl Memory {
    /// Forgets the groups `keep` rejects.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.groups.retain(|k, _| keep(k));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub group: usize,
    pub item: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where a net ends.
#[derive(Debug, Clone, PartialEq)]
pub struct End {
    /// The item, or for an end at a junction the net that leaves it.
    pub to: EndAt,
    pub x: f32,
    /// The track it runs along before turning down.
    pub track: f32,
    /// A tile's top edge, or the junction's dot.
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndAt {
    Item(usize),
    Junction(usize),
}

/// Every connector from one source: an item, or the junction where several
/// inputs of the same outputs meet.
#[derive(Debug, Clone, PartialEq)]
pub struct Net {
    pub group: usize,
    /// One item, or a junction's inputs.
    pub from: Vec<usize>,
    /// Its exit: a tile's bottom edge, or the dot.
    pub start: (f32, f32),
    /// The track its exit turns along.
    pub first_track: f32,
    /// The gutter lane it follows past rows, when it passes any.
    pub trunk: Option<f32>,
    /// Top to bottom, then left to right.
    pub ends: Vec<End>,
}

impl Net {
    pub fn is_junction(&self) -> bool {
        self.from.len() > 1
    }

    /// The polyline from the source to `end`, without repeated points.
    pub fn path(&self, end: &End) -> Vec<(f32, f32)> {
        let mut points = vec![self.start, (self.start.0, self.first_track)];
        if let Some(x) = self.trunk.filter(|_| end.track != self.first_track) {
            points.push((x, self.first_track));
            points.push((x, end.track));
        }
        points.push((end.x, end.track));
        points.push((end.x, end.y));
        simplify(points)
    }

    /// The smallest and largest `y` it is drawn at.
    pub fn span(&self) -> (f32, f32) {
        let bottom = self.ends.iter().map(|e| e.y).fold(self.start.1, f32::max);
        (self.start.1, bottom)
    }
}

/// A connector between two neighbours in a row: from a tile's right edge to
/// the next one's left.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub group: usize,
    pub from: usize,
    pub to: usize,
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
}

/// What is drawn below one row of the grid. `y` counts from the bottom of
/// that row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Band {
    pub height: f32,
    /// Wider than the grid only when more sources pass one row than its
    /// gutters and margins hold.
    pub width: f32,
    pub tiles: Vec<Placed>,
    pub nets: Vec<Net>,
    pub steps: Vec<Step>,
}

/// Lays out the groups open in one grid row, in the order of their covers.
pub fn lay_out(groups: &[Group], metrics: &Metrics, memory: &mut Memory) -> Band {
    let columns = metrics.columns();
    let basis = (columns, metrics.tile_width.to_bits());
    if memory.basis != Some(basis) {
        *memory = Memory {
            basis: Some(basis),
            groups: HashMap::new(),
        };
    }
    let graphs: Vec<Graph> = groups.iter().map(Graph::of).collect();
    let blocks: Vec<Vec<Slot>> = groups
        .iter()
        .zip(&graphs)
        .map(|(group, graph)| {
            let rows = memory.groups.entry(group.key.clone()).or_default();
            place(group, graph, metrics, columns, rows)
        })
        .collect();
    let (starts, row_count) = shelve(&blocks, columns);
    if row_count == 0 {
        return Band {
            width: metrics.width,
            ..Band::default()
        };
    }
    // Row 0 is the grid row with the covers.
    let row_of = |group: usize, item: usize| {
        if item == 0 {
            0
        } else {
            starts[group] + blocks[group][item].row + 1
        }
    };
    let mut router = Router::new(row_count, columns, metrics);
    for (g, (group, graph)) in groups.iter().zip(&graphs).enumerate() {
        router.connect(g, group, graph, &blocks[g], &|item| row_of(g, item));
    }
    let mut heights = vec![0.0f32; row_count + 1];
    for (g, group) in groups.iter().enumerate() {
        for (i, item) in group.items.iter().enumerate().skip(1) {
            let row = row_of(g, i);
            heights[row] = heights[row].max(sane(item.height));
        }
    }
    let routed = router.route(&heights);
    let mut tiles = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        for (i, item) in group.items.iter().enumerate().skip(1) {
            tiles.push(Placed {
                group: g,
                item: i,
                x: metrics.column_x(blocks[g][i].column),
                y: routed.tops[row_of(g, i)],
                width: metrics.tile_width,
                height: sane(item.height),
            });
        }
    }
    // A connector starts at its tile, which may be shorter than the row.
    let mut nets = routed.nets;
    for net in &mut nets {
        if let ([item], group) = (net.from.as_slice(), &groups[net.group]) {
            net.start.1 = if *item == 0 {
                group.cover_bottom.min(0.0)
            } else {
                routed.tops[row_of(net.group, *item)] + sane(group.items[*item].height)
            };
        }
    }
    let steps = routed
        .steps
        .into_iter()
        .map(|(group, from, to, row, column)| Step {
            group,
            from,
            to,
            x0: metrics.column_x(column) + metrics.tile_width,
            x1: metrics.column_x(column + 1),
            y: routed.tops[row] + metrics.image_middle,
        })
        .collect();
    Band {
        height: routed.tops[row_count] + heights[row_count] + BOTTOM,
        width: routed.width.max(metrics.width),
        tiles,
        nets,
        steps,
    }
}

fn sane(height: f32) -> f32 {
    if height.is_finite() {
        height.clamp(1.0, 100_000.0)
    } else {
        1.0
    }
}

/// `points` without repeats and without points inside a straight run.
fn simplify(points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for p in points {
        if out.last() == Some(&p) {
            continue;
        }
        if let [.., a, b] = out.as_slice() {
            if (a.0 == b.0 && b.0 == p.0) || (a.1 == b.1 && b.1 == p.1) {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// A group's edges, made safe: known parents only, no cycles.
struct Graph {
    parents: Vec<Vec<usize>>,
    children: Vec<Vec<usize>>,
    /// The longest way down from a root; the cover is 0 and every other
    /// item at least 1.
    generation: Vec<usize>,
    /// Parents before children, by generation and then as given.
    order: Vec<usize>,
}

impl Graph {
    fn of(group: &Group) -> Self {
        let n = group.items.len();
        let mut parents: Vec<Vec<usize>> = Vec::with_capacity(n);
        for (i, item) in group.items.iter().enumerate() {
            let mut known: Vec<usize> = Vec::new();
            // The cover stays in its grid cell, so nothing leads to it.
            for &p in item.parents.iter().filter(|&&p| i > 0 && p < n && p != i) {
                if !known.contains(&p) {
                    known.push(p);
                }
            }
            parents.push(known);
        }
        let mut generation = vec![usize::from(n > 0); n];
        loop {
            let mut children = vec![Vec::new(); n];
            let mut waiting: Vec<usize> = parents.iter().map(Vec::len).collect();
            for (i, ps) in parents.iter().enumerate() {
                for &p in ps {
                    children[p].push(i);
                }
            }
            generation.iter_mut().for_each(|g| *g = 1);
            if let Some(cover) = generation.first_mut() {
                *cover = 0;
            }
            let mut ready: Vec<usize> = (0..n).filter(|&i| waiting[i] == 0).collect();
            let mut at = 0;
            while at < ready.len() {
                let i = ready[at];
                at += 1;
                for &c in &children[i] {
                    generation[c] = generation[c].max(generation[i] + 1);
                    waiting[c] -= 1;
                    if waiting[c] == 0 {
                        ready.push(c);
                    }
                }
            }
            if ready.len() == n {
                ready.sort_by_key(|&i| (generation[i], i));
                return Self {
                    parents,
                    children,
                    generation,
                    order: ready,
                };
            }
            // A cycle: what it holds up stands without parents.
            for (i, ps) in parents.iter_mut().enumerate() {
                if waiting[i] > 0 {
                    ps.clear();
                }
            }
        }
    }

    /// Whether `item` shares a parent with another shown item.
    fn has_sibling(&self, item: usize) -> bool {
        self.parents[item]
            .iter()
            .any(|&p| self.children[p].len() > 1)
    }

    /// How many items follow `item` one after another.
    fn run(&self, item: usize) -> usize {
        let mut length = 1;
        let mut at = item;
        while let [only] = self.children[at].as_slice() {
            if self.parents[*only].len() != 1 {
                break;
            }
            length += 1;
            at = *only;
        }
        length
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Slot {
    row: usize,
    column: usize,
}

/// Gives every item of the group a slot: its remembered one where that still
/// fits, else a free one near its parents. Returned rows count only rows with
/// a shown item.
fn place(
    group: &Group,
    graph: &Graph,
    metrics: &Metrics,
    columns: usize,
    rows: &mut Rows,
) -> Vec<Slot> {
    let n = group.items.len();
    if n <= 1 {
        return vec![Slot::default(); n];
    }
    let index: HashMap<&str, usize> = group
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.key.as_str(), i))
        .collect();
    let mut board = Board::new(rows, &index, columns, n);
    // Remembered slots first, parents before children.
    for &i in graph.order.iter().filter(|&&i| i != 0) {
        if index[group.items[i].key.as_str()] != i {
            continue;
        }
        if let Some(slot) = board.remembered[i] {
            if board.fits(graph, i, slot) {
                board.slots[i] = Some(slot);
                continue;
            }
            board.cells[slot.row][slot.column] = None;
        }
    }
    let cover_column = nearest_column(metrics, columns, group.cover_x);
    // Then the new ones, siblings together.
    for &i in graph.order.iter().filter(|&&i| i != 0) {
        if board.slots[i].is_some() {
            continue;
        }
        let siblings: Vec<usize> = match graph.parents[i].first() {
            Some(&p) => graph.children[p]
                .iter()
                .copied()
                .filter(|&s| {
                    board.slots[s].is_none()
                        && s != 0
                        && graph.parents[s] == graph.parents[i]
                        && graph.generation[s] == graph.generation[i]
                })
                .collect(),
            None => graph
                .order
                .iter()
                .copied()
                .filter(|&s| {
                    s != 0
                        && board.slots[s].is_none()
                        && graph.parents[s].is_empty()
                })
                .collect(),
        };
        board.place(graph, i, &siblings, cover_column);
    }
    board.finish(group, rows)
}

fn nearest_column(metrics: &Metrics, columns: usize, x: f32) -> usize {
    let at = (x - metrics.column_centre(0)) / (metrics.tile_width + GUTTER);
    if at.is_finite() {
        (at.round().max(0.0) as usize).min(columns - 1)
    } else {
        0
    }
}

/// The slots while a group is placed.
struct Board {
    columns: usize,
    /// Shown items by row and column. A row's identity is its place here;
    /// inserting one renumbers the slots below it.
    cells: Vec<Vec<Option<usize>>>,
    /// The hidden items' keys, kept where they were.
    hidden: Vec<Vec<Option<String>>>,
    remembered: Vec<Option<Slot>>,
    slots: Vec<Option<Slot>>,
}

impl Board {
    fn new(rows: &Rows, index: &HashMap<&str, usize>, columns: usize, n: usize) -> Self {
        let mut board = Self {
            columns,
            cells: vec![vec![None; columns]; rows.len()],
            hidden: vec![vec![None; columns]; rows.len()],
            remembered: vec![None; n],
            slots: vec![None; n],
        };
        for (r, row) in rows.iter().enumerate() {
            for (c, key) in row.iter().enumerate().take(columns) {
                let Some(key) = key else { continue };
                match index.get(key.as_str()) {
                    Some(&i) if i != 0 => {
                        board.cells[r][c] = Some(i);
                        board.remembered[i] = Some(Slot { row: r, column: c });
                    }
                    Some(_) => {}
                    None => board.hidden[r][c] = Some(key.clone()),
                }
            }
        }
        board
    }

    /// Whether `slot` still suits `item`: below its parents, or right after
    /// its only one.
    fn fits(&self, graph: &Graph, item: usize, slot: Slot) -> bool {
        let parents = &graph.parents[item];
        parents.iter().filter(|&&p| p != 0).all(|&p| {
            self.slots[p].is_some_and(|at| {
                at.row < slot.row
                    || (parents.len() == 1
                        && at.row == slot.row
                        && at.column + 1 == slot.column)
            })
        })
    }

    fn put(&mut self, item: usize, slot: Slot) {
        self.cells[slot.row][slot.column] = Some(item);
        self.slots[item] = Some(slot);
    }

    fn insert_row(&mut self, at: usize) {
        self.cells.insert(at, vec![None; self.columns]);
        self.hidden.insert(at, vec![None; self.columns]);
        for slot in self
            .slots
            .iter_mut()
            .chain(self.remembered.iter_mut())
            .flatten()
        {
            if slot.row >= at {
                slot.row += 1;
            }
        }
    }

    /// The start of the free run of `length` slots in `row` nearest `wanted`.
    fn free_run(&self, row: usize, length: usize, wanted: usize) -> Option<usize> {
        (0..=self.columns.checked_sub(length)?)
            .filter(|&c| self.cells[row][c..c + length].iter().all(Option::is_none))
            .min_by_key(|&c| c.abs_diff(wanted))
    }

    fn place(&mut self, graph: &Graph, first: usize, group: &[usize], cover_column: usize) {
        let parents = &graph.parents[first];
        let count = group.len();
        let placed: Vec<Slot> = parents
            .iter()
            .filter_map(|&p| self.slots[p])
            .collect();
        // A run of single edits reads left to right in one row.
        if let ([p], 1) = (parents.as_slice(), count) {
            if let Some(at) = self.slots[*p].filter(|_| {
                *p != 0 && graph.children[*p].len() == 1 && !graph.has_sibling(*p)
            }) {
                let next = at.column + 1;
                if next < self.columns && self.cells[at.row][next].is_none() {
                    return self.put(
                        first,
                        Slot {
                            row: at.row,
                            column: next,
                        },
                    );
                }
                if next == self.columns {
                    return self.place_rows(graph, first, group, Some(at.row), Some(0));
                }
            }
        }
        let below = placed.iter().map(|s| s.row).max();
        let centre = if placed.is_empty() {
            cover_column as f32
        } else {
            placed.iter().map(|s| s.column as f32).sum::<f32>() / placed.len() as f32
        };
        // An item followed by a run starts far enough left to fit it.
        let run = if count == 1 { graph.run(first) } else { 1 };
        let wide = per_row(count, self.columns).max(run.min(self.columns));
        let start = if count == 1 {
            centre.round().min((self.columns - wide) as f32)
        } else {
            (centre - (wide as f32 - 1.0) / 2.0).round()
        };
        let start = (start.max(0.0) as usize).min(self.columns - wide.min(self.columns));
        self.place_rows(graph, first, group, below, Some(start));
    }

    /// Puts `group` in the first row below `below` that is of its generation
    /// and has room, else in rows of its own there.
    fn place_rows(
        &mut self,
        graph: &Graph,
        first: usize,
        group: &[usize],
        below: Option<usize>,
        start: Option<usize>,
    ) {
        let generation = graph.generation[first];
        let start = start.unwrap_or(0);
        let mut row = below.map_or(0, |r| r + 1);
        while row < self.cells.len() {
            let mut shown = self.cells[row].iter().flatten().peekable();
            if shown.peek().is_none() {
                // Only hidden items were here: their rows stay theirs unless
                // nothing else follows.
                row += 1;
                continue;
            }
            if shown.any(|&i| graph.generation[i] != generation) {
                break;
            }
            // A new sibling joins the end of its family's row.
            let family = self.cells[row]
                .iter()
                .enumerate()
                .filter(|(_, i)| i.is_some_and(|i| graph.parents[i] == graph.parents[first]))
                .map(|(c, _)| c + 1)
                .max();
            let wanted = family.unwrap_or(start);
            if let Some(at) = self.free_run(row, group.len(), wanted) {
                for (k, &item) in group.iter().enumerate() {
                    self.put(
                        item,
                        Slot {
                            row,
                            column: at + k,
                        },
                    );
                }
                return;
            }
            row += 1;
        }
        let each = per_row(group.len(), self.columns);
        for (k, chunk) in group.chunks(each).enumerate() {
            self.insert_row(row + k);
            let start = start.min(self.columns - each);
            for (j, &item) in chunk.iter().enumerate() {
                self.put(
                    item,
                    Slot {
                        row: row + k,
                        column: start + j,
                    },
                );
            }
        }
    }

    /// Writes the slots back to memory and numbers the rows that show
    /// something.
    fn finish(self, group: &Group, rows: &mut Rows) -> Vec<Slot> {
        let mut shown_row = vec![0; self.cells.len()];
        let mut count = 0;
        rows.clear();
        for (r, cells) in self.cells.iter().enumerate() {
            shown_row[r] = count;
            count += usize::from(cells.iter().any(Option::is_some));
            let row: Vec<Option<String>> = cells
                .iter()
                .zip(&self.hidden[r])
                .map(|(shown, hidden)| match shown {
                    Some(i) => Some(group.items[*i].key.clone()),
                    None => hidden.clone(),
                })
                .collect();
            if row.iter().any(Option::is_some) {
                rows.push(row);
            }
        }
        self.slots
            .into_iter()
            .map(|slot| {
                let slot = slot.unwrap_or_default();
                Slot {
                    row: shown_row.get(slot.row).copied().unwrap_or(0),
                    column: slot.column,
                }
            })
            .collect()
    }
}

/// Items per row when `count` wrap into `columns`, without a lone straggler.
fn per_row(count: usize, columns: usize) -> usize {
    count.div_ceil(count.div_ceil(columns).max(1)).max(1)
}

/// The first row of each group: beside the groups before it when they use
/// other columns, else below them. Also the number of rows.
fn shelve(blocks: &[Vec<Slot>], columns: usize) -> (Vec<usize>, usize) {
    struct Shelf {
        top: usize,
        rows: usize,
        used: Vec<bool>,
    }
    let mut shelves: Vec<Shelf> = Vec::new();
    let mut starts = Vec::with_capacity(blocks.len());
    for block in blocks {
        let items = block.get(1..).unwrap_or_default();
        let Some(rows) = items.iter().map(|s| s.row + 1).max() else {
            starts.push(0);
            continue;
        };
        let left = items.iter().map(|s| s.column).min().unwrap_or(0);
        let right = items.iter().map(|s| s.column).max().unwrap_or(0);
        // Only the last shelf can still grow without moving another group.
        let last = shelves.len().wrapping_sub(1);
        let free = shelves
            .iter()
            .enumerate()
            .position(|(at, shelf)| {
                (rows <= shelf.rows || at == last) && !shelf.used[left..=right].contains(&true)
            });
        let at = free.unwrap_or_else(|| {
            let top = shelves.last().map_or(0, |s| s.top + s.rows);
            shelves.push(Shelf {
                top,
                rows: 0,
                used: vec![false; columns],
            });
            shelves.len() - 1
        });
        let shelf = &mut shelves[at];
        shelf.rows = shelf.rows.max(rows);
        shelf.used[left..=right].fill(true);
        starts.push(shelf.top);
    }
    let rows = shelves.last().map_or(0, |s| s.top + s.rows);
    (starts, rows)
}

/// A net before its tracks are known. Channel `c` lies between rows `c` and
/// `c + 1`.
struct Draft {
    group: usize,
    from: Vec<usize>,
    channel: usize,
    /// The source's centre; a junction's is its dot.
    x: f32,
    ends: Vec<DraftEnd>,
    trunk: Option<f32>,
}

struct DraftEnd {
    to: EndAt,
    channel: usize,
    x: f32,
}

struct Routed {
    /// Each row's top; row 0's bottom is 0.
    tops: Vec<f32>,
    width: f32,
    nets: Vec<Net>,
    steps: Vec<(usize, usize, usize, usize, usize)>,
}

struct Router<'a> {
    rows: usize,
    columns: usize,
    metrics: &'a Metrics,
    nets: Vec<Draft>,
    /// `(group, from, to, row, column of from)`.
    steps: Vec<(usize, usize, usize, usize, usize)>,
}

impl<'a> Router<'a> {
    fn new(rows: usize, columns: usize, metrics: &'a Metrics) -> Self {
        Self {
            rows,
            columns,
            metrics,
            nets: Vec::new(),
            steps: Vec::new(),
        }
    }

    /// Adds a group's connectors: one net per source, and one per set of
    /// inputs that outputs share.
    fn connect(
        &mut self,
        g: usize,
        group: &Group,
        graph: &Graph,
        slots: &[Slot],
        row_of: &dyn Fn(usize) -> usize,
    ) {
        let x_of = |item: usize| {
            if item == 0 {
                group.cover_x
            } else {
                self.metrics.column_centre(slots[item].column)
            }
        };
        let mut ends: Vec<Vec<DraftEnd>> = (0..slots.len()).map(|_| Vec::new()).collect();
        let mut joins: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
        let mut join_of: HashMap<Vec<usize>, usize> = HashMap::new();
        for &item in &graph.order {
            match graph.parents[item].as_slice() {
                [] => {}
                [p] if *p != 0 && row_of(*p) == row_of(item) => {
                    self.steps
                        .push((g, *p, item, row_of(item), slots[*p].column))
                }
                [p] => ends[*p].push(DraftEnd {
                    to: EndAt::Item(item),
                    channel: row_of(item) - 1,
                    x: x_of(item),
                }),
                inputs => {
                    let mut key = inputs.to_vec();
                    key.sort_unstable();
                    let at = *join_of.entry(key.clone()).or_insert_with(|| {
                        joins.push((key, Vec::new()));
                        joins.len() - 1
                    });
                    joins[at].1.push(item);
                }
            }
        }
        // Junctions follow the sources' nets, so an end can name one.
        let sources: usize = (0..slots.len())
            .filter(|&i| {
                !ends[i].is_empty() || joins.iter().any(|(inputs, _)| inputs.contains(&i))
            })
            .count();
        let base = self.nets.len() + sources;
        let mut junctions = Vec::with_capacity(joins.len());
        for (at, (inputs, outputs)) in joins.into_iter().enumerate() {
            let channel = outputs.iter().map(|&o| row_of(o) - 1).min().unwrap_or(0);
            let middle =
                inputs.iter().map(|&i| x_of(i)).sum::<f32>() / inputs.len().max(1) as f32;
            // Above the output nearest its inputs, so it drops straight in.
            let x = outputs
                .iter()
                .filter(|&&o| row_of(o) - 1 == channel)
                .map(|&o| x_of(o))
                .min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()))
                .unwrap_or(middle);
            for &input in &inputs {
                ends[input].push(DraftEnd {
                    to: EndAt::Junction(base + at),
                    channel,
                    x,
                });
            }
            junctions.push(Draft {
                group: g,
                from: inputs,
                channel,
                x,
                ends: outputs
                    .into_iter()
                    .map(|o| DraftEnd {
                        to: EndAt::Item(o),
                        channel: row_of(o) - 1,
                        x: x_of(o),
                    })
                    .collect(),
                trunk: None,
            });
        }
        for (item, ends) in ends.into_iter().enumerate() {
            if !ends.is_empty() {
                self.nets.push(Draft {
                    group: g,
                    from: vec![item],
                    channel: row_of(item),
                    x: x_of(item),
                    ends,
                    trunk: None,
                });
            }
        }
        debug_assert_eq!(self.nets.len(), base);
        self.nets.extend(junctions);
    }

    fn route(mut self, heights: &[f32]) -> Routed {
        for net in &mut self.nets {
            net.ends
                .sort_by(|a, b| a.channel.cmp(&b.channel).then(a.x.total_cmp(&b.x)));
        }
        let width = self.assign_trunks();
        let exits = self.assign_exits();
        let channels = self.assign_tracks(&exits);

        let mut tops = vec![0.0f32; self.rows + 1];
        let mut channel_top = vec![0.0f32; self.rows];
        let mut bottom = 0.0;
        for row in 1..=self.rows {
            channel_top[row - 1] = bottom;
            tops[row] = bottom + channels[row - 1].height();
            bottom = tops[row] + heights[row];
        }
        let track_y = |net: usize, channel: usize| {
            channel_top[channel] + channels[channel].offset(net)
        };
        let dot_y = |channel: usize| channel_top[channel] + channels[channel].dot();
        let nets = (0..self.nets.len())
            .map(|n| {
                let net = &self.nets[n];
                let junction = net.from.len() > 1;
                let start_y = if junction {
                    dot_y(net.channel)
                } else {
                    channel_top[net.channel]
                };
                Net {
                    group: net.group,
                    from: net.from.clone(),
                    start: (exits[n], start_y),
                    first_track: track_y(n, net.channel),
                    trunk: net.trunk,
                    ends: net
                        .ends
                        .iter()
                        .map(|end| End {
                            to: end.to,
                            x: end.x,
                            track: track_y(n, end.channel),
                            y: match end.to {
                                EndAt::Item(_) => tops[end.channel + 1],
                                EndAt::Junction(_) => dot_y(end.channel),
                            },
                        })
                        .collect(),
                }
            })
            .collect();
        Routed {
            tops,
            width,
            nets,
            steps: self.steps,
        }
    }

    /// Gives every net that passes rows a lane in one gutter or margin, for
    /// the rows it passes. Returns the width the right margin needs.
    fn assign_trunks(&mut self) -> f32 {
        let capacity = ((GUTTER - 2.0 * CLEARANCE) / LANE) as usize + 1;
        // Where a connector between neighbours occupies a gutter.
        let blocked: HashSet<(usize, usize)> = self
            .steps
            .iter()
            .map(|&(_, _, _, row, column)| (row, column + 1))
            .collect();
        // Per gutter, per lane: the channels it is taken in.
        let mut gutters: Vec<Vec<Vec<(usize, usize)>>> =
            (0..=self.columns).map(|_| Vec::new()).collect();
        let mut order: Vec<usize> = (0..self.nets.len())
            .filter(|&n| {
                let net = &self.nets[n];
                net.ends.last().is_some_and(|e| e.channel > net.channel)
            })
            .collect();
        // Short trunks first: they take the lanes nearest their tiles.
        order.sort_by_key(|&n| {
            let net = &self.nets[n];
            (net.ends.last().map_or(0, |e| e.channel) - net.channel, n)
        });
        let mut right = self.metrics.width;
        for n in order {
            let net = &self.nets[n];
            let (from, to) = (
                net.channel,
                net.ends.last().map_or(net.channel, |e| e.channel),
            );
            let passed: Vec<f32> = net
                .ends
                .iter()
                .filter(|e| e.channel > from)
                .map(|e| e.x)
                .collect();
            let target = passed.iter().sum::<f32>() / passed.len().max(1) as f32;
            let free = |lanes: &[Vec<(usize, usize)>], max: usize| {
                (0..max).find(|&lane| {
                    lanes
                        .get(lane)
                        .is_none_or(|taken| taken.iter().all(|&(a, b)| b < from || a > to))
                })
            };
            let mut best: Option<(f32, usize, usize)> = None;
            for (gutter, lanes) in gutters.iter().enumerate() {
                let inner = gutter > 0 && gutter < self.columns;
                if inner && (from + 1..=to).any(|row| blocked.contains(&(row, gutter))) {
                    continue;
                }
                let max = if gutter == self.columns {
                    usize::MAX
                } else {
                    capacity
                };
                let Some(lane) = free(lanes, max) else {
                    continue;
                };
                let x = self.lane_x(gutter, lane);
                let cost = (x - net.x).abs() + (x - target).abs();
                if best.is_none_or(|(c, _, _)| cost < c) {
                    best = Some((cost, gutter, lane));
                }
            }
            // The right margin always has a lane.
            let Some((_, gutter, lane)) = best else {
                continue;
            };
            let lanes = &mut gutters[gutter];
            if lanes.len() <= lane {
                lanes.resize_with(lane + 1, Vec::new);
            }
            lanes[lane].push((from, to));
            let x = self.lane_x(gutter, lane);
            right = right.max(x + CLEARANCE);
            self.nets[n].trunk = Some(x);
        }
        right
    }

    /// Lanes go outwards from the tiles in the margins, and left to right in
    /// a gutter.
    fn lane_x(&self, gutter: usize, lane: usize) -> f32 {
        let offset = CLEARANCE + lane as f32 * LANE;
        if gutter == 0 {
            // Four lanes, as in a gutter: 2 px from the edge at most.
            MARGIN - CLEARANCE + 2.0 - lane as f32 * LANE.min(3.5)
        } else {
            self.metrics.column_x(gutter - 1) + self.metrics.tile_width + offset
        }
    }

    /// Where each source leaves its tile: the middle, or beside it when
    /// another source's connector arrives right below.
    fn assign_exits(&self) -> Vec<f32> {
        // Arrivals per channel: `(x, net)`, sorted.
        let mut arrivals: Vec<Vec<(f32, usize)>> = vec![Vec::new(); self.rows];
        for (n, net) in self.nets.iter().enumerate() {
            for end in &net.ends {
                arrivals[end.channel].push((end.x, n));
            }
        }
        for list in &mut arrivals {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let reach = (self.metrics.tile_width / 2.0 - 10.0).max(0.0);
        self.nets
            .iter()
            .enumerate()
            .map(|(n, net)| {
                if net.from.len() > 1 {
                    return net.x;
                }
                let list = &arrivals[net.channel];
                let near = |x: f32, distance: f32| {
                    let from = list.partition_point(|a| a.0 <= x - distance);
                    list[from..].iter().take_while(move |a| a.0 < x + distance)
                };
                let clear = |x: f32| {
                    near(x, VERTICAL).all(|&(at, owner)| owner == n && at == x)
                };
                // Straight down into an output of its own that is almost below.
                if let Some(&(x, _)) =
                    near(net.x, 12.0f32.min(reach + 0.1)).find(|&&(x, o)| o == n && clear(x))
                {
                    return x;
                }
                let steps = (reach / VERTICAL) as i32;
                (0..=steps)
                    .flat_map(|k| [k, -k])
                    .map(|k| net.x + k as f32 * VERTICAL)
                    .find(|&x| clear(x))
                    .unwrap_or(net.x)
            })
            .collect()
    }

    /// Gives every net a track in each channel where it turns.
    fn assign_tracks(&self, exits: &[f32]) -> Vec<Channel> {
        let mut spans: Vec<Vec<(f32, f32, usize, bool)>> = vec![Vec::new(); self.rows];
        let mut dots = vec![false; self.rows];
        for (n, net) in self.nets.iter().enumerate() {
            let mut at = 0;
            let junction = net.from.len() > 1;
            dots[net.channel] |= junction;
            let mut channel = net.channel;
            loop {
                let first = channel == net.channel;
                let mut lo = f32::INFINITY;
                let mut hi = f32::NEG_INFINITY;
                let mut cover = |x: f32| {
                    lo = lo.min(x);
                    hi = hi.max(x);
                };
                if first {
                    cover(exits[n]);
                }
                if let Some(x) = net.trunk {
                    cover(x);
                }
                while let Some(end) = net.ends.get(at).filter(|e| e.channel == channel) {
                    cover(end.x);
                    at += 1;
                }
                // Straight down needs no track.
                if hi > lo {
                    spans[channel].push((lo, hi, n, junction && first));
                }
                match net.ends.get(at) {
                    Some(end) => channel = end.channel,
                    None => break,
                }
            }
        }
        spans
            .into_iter()
            .zip(dots)
            .map(|(spans, dots)| Channel::pack(spans, dots))
            .collect()
    }
}

/// One channel's tracks: the sources' above the dots, the junctions' below.
struct Channel {
    upper: usize,
    lower: usize,
    dots: bool,
    tracks: HashMap<usize, (bool, usize)>,
}

impl Channel {
    fn pack(mut spans: Vec<(f32, f32, usize, bool)>, dots: bool) -> Self {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut ends: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
        let mut tracks = HashMap::with_capacity(spans.len());
        for (lo, hi, net, below) in spans {
            let list = &mut ends[usize::from(below)];
            let at = list
                .iter()
                .position(|&end| end + TRACK <= lo)
                .unwrap_or_else(|| {
                    list.push(0.0);
                    list.len() - 1
                });
            list[at] = hi;
            tracks.insert(net, (below, at));
        }
        Self {
            upper: ends[0].len(),
            lower: ends[1].len(),
            dots,
            tracks,
        }
    }

    fn dot(&self) -> f32 {
        CHANNEL_TOP + self.upper as f32 * TRACK + DOT_ROOM / 2.0
    }

    /// Where `net` turns, from the channel's top. One that runs straight
    /// through never turns, so any place on its line does.
    fn offset(&self, net: usize) -> f32 {
        match self.tracks.get(&net) {
            Some(&(false, track)) => CHANNEL_TOP + track as f32 * TRACK,
            Some(&(true, track)) => self.dot() + DOT_ROOM / 2.0 + track as f32 * TRACK,
            None => CHANNEL_TOP,
        }
    }

    fn height(&self) -> f32 {
        let dots = if self.dots { DOT_ROOM } else { 0.0 };
        let tracks = (self.upper + self.lower) as f32 * TRACK;
        (CHANNEL_TOP + tracks + dots + APPROACH).max(MIN_CHANNEL)
    }
}

#[cfg(test)]
#[path = "linked_tiles_tests.rs"]
mod tests;
