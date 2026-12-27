//! A plugin's file view of a folder (ADR 0035): the pane's own listing with
//! some files gathered into groups. Turns the listing and the groups into the
//! grid's cells, places each open group's items under its row
//! (`linked_tiles`), and answers what is near a scroll position, where a file
//! is, and where the arrow keys go.
//!
//! Lengths are design pixels in the scrolled content. Pure: no toolkit types.

use std::collections::{HashMap, HashSet};

use explorer_platform::installed_plugins::file_view::{
    FileGroup, FileItem, FileReference, FileViewUpdate,
};

use super::linked_tiles::{self, Band, Group, Item, Memory, Metrics};
use super::selection::VisibleRows;

/// The view's groups as the backend last sent them.
#[derive(Debug, Clone, Default)]
pub struct Groups {
    by_id: HashMap<String, FileGroup>,
    /// The groups of a change that is still arriving.
    arriving: Vec<FileViewUpdate>,
    /// Bumped by every applied change.
    revision: u64,
}

/// The most frames of one change held back before it is applied anyway.
const MAX_FRAMES: usize = 4_096;

impl Groups {
    /// Takes one frame; returns whether a whole change was applied, or why
    /// it cannot be.
    pub fn receive(&mut self, update: FileViewUpdate) -> Result<bool, String> {
        let more = update.more;
        if self.arriving.len() >= MAX_FRAMES {
            self.arriving.clear();
            return Err("File view change has too many frames".into());
        }
        self.arriving.push(update);
        if more {
            return Ok(false);
        }
        let mut changed: Vec<String> = Vec::new();
        for frame in std::mem::take(&mut self.arriving) {
            if frame.reset {
                self.by_id.clear();
            }
            for id in &frame.removed {
                self.by_id.remove(id);
            }
            for group in frame.groups {
                changed.push(group.id.clone());
                self.by_id.insert(group.id.clone(), group);
            }
            for part in frame.parts {
                let group = (self.by_id.get_mut(&part.id))
                    .filter(|_| changed.contains(&part.id))
                    .ok_or("File view continues a group it did not send")?;
                group.members.extend(part.members);
                group.items.extend(part.items);
            }
        }
        for group in changed.iter().filter_map(|id| self.by_id.get(id)) {
            group.check_whole().map_err(|e| e.to_string())?;
        }
        self.revision += 1;
        Ok(true)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn get(&self, id: &str) -> Option<&FileGroup> {
        self.by_id.get(id)
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    fn open(&self) -> impl Iterator<Item = &FileGroup> {
        self.by_id.values().filter(|g| g.open)
    }

    /// The shown tile of `path`: its group, and its item when it is one of
    /// an open group's.
    pub fn find(&self, path: &str) -> Option<(&FileGroup, Option<&FileItem>)> {
        let item = self.open().find_map(|g| {
            g.items
                .iter()
                .find(|i| i.available && i.path.as_deref() == Some(path))
                .map(|i| (g, Some(i)))
        });
        item.or_else(|| {
            self.by_id
                .values()
                .find(|g| g.available && g.path.as_deref() == Some(path))
                .map(|g| (g, None))
        })
    }

    /// The tile showing `path`: the group and item named by `item`, or else
    /// the grid's own, where a cover comes before an item with its path (an
    /// image later saved over it).
    pub fn tile(
        &self,
        path: &str,
        item: Option<&(String, String)>,
    ) -> Option<(&FileGroup, Option<&FileItem>)> {
        if let Some((group, item)) = item {
            let group = self.get(group)?;
            let item = group.items.iter().find(|i| i.id == *item)?;
            return Some((group, Some(item)));
        }
        let mut groups = self.by_id.values();
        let cover = groups.find(|g| g.path.as_deref() == Some(path));
        cover.map(|g| (g, None)).or_else(|| self.find(path))
    }

    /// The reference to `path` on one of the shown tiles.
    pub fn reference(&self, path: &str) -> Option<&FileReference> {
        self.open()
            .flat_map(|g| &g.items)
            .flat_map(|i| &i.references)
            .find(|r| r.available && r.path == path)
    }

    /// Whether `path` is one of the files a tile stands for and has none of
    /// its own.
    pub fn hides(&self, path: &str) -> bool {
        self.by_id
            .values()
            .any(|g| g.members.iter().any(|m| m == path))
            && self.find(path).is_none()
    }

    pub fn has_item(&self, id: &str) -> bool {
        self.group_of(id).is_some()
    }

    /// The shown items' ids.
    pub fn item_ids(&self) -> impl Iterator<Item = &str> {
        self.open().flat_map(|g| &g.items).map(|i| i.id.as_str())
    }

    /// Where the shown items' files are, by item.
    pub fn paths(&self) -> HashMap<String, String> {
        let covers = self.by_id.values().filter(|g| g.available);
        let covers = covers.map(|g| (&g.id, &g.path));
        let items = self.open().flat_map(|g| &g.items).filter(|i| i.available);
        let all = covers.chain(items.map(|i| (&i.id, &i.path)));
        all.filter_map(|(id, path)| Some((id.clone(), path.clone()?)))
            .collect()
    }

    /// The open group item `id` is in.
    pub fn group_of(&self, id: &str) -> Option<&str> {
        self.open()
            .find(|g| g.items.iter().any(|i| i.id == id))
            .map(|g| g.id.as_str())
    }

    /// The items related to the `selected` files: everything they were made
    /// from and everything made from them. `None` when nothing is, so nothing
    /// is set apart.
    pub fn lineage(&self, selected: impl Fn(&str) -> bool) -> Option<HashSet<(String, String)>> {
        let mut related = HashSet::new();
        for group in self.open() {
            let index: HashMap<&str, usize> = group
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| (item.id.as_str(), i))
                .collect();
            let parents: Vec<Vec<usize>> = group
                .items
                .iter()
                .map(|item| {
                    item.parents
                        .iter()
                        .filter_map(|p| index.get(p.as_str()).copied())
                        .collect()
                })
                .collect();
            let mut children = vec![Vec::new(); group.items.len()];
            for (i, ps) in parents.iter().enumerate() {
                for &p in ps {
                    children[p].push(i);
                }
            }
            let picked: Vec<usize> = group
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    item.path
                        .as_deref()
                        .is_some_and(|p| item.available && selected(p))
                })
                .map(|(i, _)| i)
                .collect();
            for edges in [&parents, &children] {
                let mut seen = vec![false; group.items.len()];
                let mut ahead = picked.clone();
                while let Some(at) = ahead.pop() {
                    if !std::mem::replace(&mut seen[at], true) {
                        ahead.extend(&edges[at]);
                    }
                }
                related.extend(
                    seen.iter()
                        .enumerate()
                        .filter(|(_, seen)| **seen)
                        .map(|(i, _)| (group.id.clone(), group.items[i].id.clone())),
                );
            }
        }
        // One item alone is related to nothing.
        (related.len() > 1).then_some(related)
    }
}

/// One cell of the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    /// The name being typed for a new entry.
    Create,
    /// An entry of the listing, by position.
    Entry(usize),
    /// A group, with its cover's position when that is listed.
    Group { id: String, cover: Option<usize> },
}

/// The cells: the listing in its order, each group at its cover's place and
/// its other files left out; groups whose cover is not listed follow, oldest
/// first.
pub fn cells(
    listing: impl Iterator<Item = (usize, String)>,
    groups: &Groups,
    creating: bool,
    filtered: bool,
) -> Vec<Cell> {
    let covers: HashMap<&str, &str> = groups
        .by_id
        .values()
        .filter_map(|g| Some((g.path.as_deref()?, g.id.as_str())))
        .collect();
    let member_of: HashMap<&str, &str> = groups
        .by_id
        .values()
        .flat_map(|g| g.members.iter().map(|m| (m.as_str(), g.id.as_str())))
        .collect();
    let mut cells: Vec<Cell> = creating.then_some(Cell::Create).into_iter().collect();
    let mut listed: HashSet<&str> = HashSet::new();
    let mut kept: Vec<(usize, &str)> = Vec::new();
    for (pos, path) in listing {
        if let Some(&id) = covers.get(path.as_str()) {
            listed.insert(id);
            cells.push(Cell::Group {
                id: id.to_string(),
                cover: Some(pos),
            });
        } else if let Some(&id) = member_of.get(path.as_str()) {
            kept.push((pos, id));
        } else {
            cells.push(Cell::Entry(pos));
        }
    }
    if filtered {
        // A match inside a group whose cover does not match shows by itself.
        cells.extend(
            kept.into_iter()
                .filter(|(_, id)| !listed.contains(id))
                .map(|(pos, _)| Cell::Entry(pos)),
        );
        return cells;
    }
    let mut loose: Vec<&FileGroup> = groups
        .by_id
        .values()
        .filter(|g| !listed.contains(g.id.as_str()))
        .collect();
    loose.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    cells.extend(loose.into_iter().map(|g| Cell::Group {
        id: g.id.clone(),
        cover: None,
    }));
    cells
}

/// The sizes the grid is laid out in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub columns: usize,
    /// The scrolled content's width.
    pub width: f32,
    /// The grid's side and top padding.
    pub pad_x: f32,
    pub pad_y: f32,
    pub gap: f32,
    pub cell_width: f32,
    /// A cell's visible height, and the distance between rows.
    pub cell_height: f32,
    pub pitch: f32,
    pub item: ItemSizes,
}

impl Sizes {
    fn cell_x(&self, column: usize) -> f32 {
        self.pad_x + column as f32 * (self.cell_width + self.gap)
    }
}

/// A tile of an open group: a picture over a line of text, then what else it
/// says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemSizes {
    pub width: f32,
    pub image: f32,
}

pub const ITEM_BORDER: f32 = 1.0;
pub const ITEM_PAD: f32 = 5.0;
pub const ITEM_LABEL: f32 = 18.0;
/// The place a file outside the folder has: its kind and its path.
pub const ITEM_PLACE: f32 = 28.0;
pub const ITEM_STATUS: f32 = 14.0;
pub const ITEM_HINT: f32 = 16.0;

impl ItemSizes {
    /// As wide as a grid column at its narrowest, within reason and within a
    /// pane `width` wide.
    pub fn of(cell_min_width: f32, width: f32) -> Self {
        let room = (width - 2.0 * linked_tiles::MARGIN).max(48.0);
        let width = cell_min_width.clamp(104.0, 220.0).min(room);
        Self {
            width,
            image: ((width - 2.0 * (ITEM_BORDER + ITEM_PAD)) * 51.0 / 80.0).round(),
        }
    }

    pub fn card(&self, item: &FileItem) -> f32 {
        let more = if item.place.is_some() {
            ITEM_PLACE
        } else if item.status.is_some() {
            ITEM_STATUS
        } else {
            0.0
        };
        2.0 * (ITEM_BORDER + ITEM_PAD) + self.image + ITEM_LABEL + more
    }

    pub fn height(&self, item: &FileItem) -> f32 {
        self.card(item) + if item.hint.is_some() { ITEM_HINT } else { 0.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    fn centre(&self) -> f32 {
        self.x + self.width / 2.0
    }
}

/// A row of the grid and what is open under it.
#[derive(Debug, Clone)]
pub struct Row {
    pub top: f32,
    /// Its first cell.
    pub first: usize,
    /// The ids of the open groups under it, in the order of `band`'s groups.
    pub open: Vec<String>,
    pub band: Option<Band>,
    /// Where the band's own `y` starts.
    pub band_top: f32,
    pub bottom: f32,
}

/// The view laid out.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub cells: Vec<Cell>,
    pub rows: Vec<Row>,
    pub height: f32,
    spots: Spots,
}

/// The files that can be selected, in reading order.
#[derive(Debug, Clone, Default)]
pub struct Spots {
    paths: Vec<String>,
    rects: Vec<Rect>,
    index: HashMap<String, usize>,
}

impl VisibleRows for Spots {
    fn len(&self) -> usize {
        self.paths.len()
    }
    fn path(&self, index: usize) -> String {
        self.paths.get(index).cloned().unwrap_or_default()
    }
    fn index_of(&self, path: &str) -> Option<usize> {
        self.index.get(path).copied()
    }
}

impl Spots {
    pub fn push(&mut self, path: &str, rect: Rect) {
        if self.index.contains_key(path) {
            return;
        }
        self.index.insert(path.to_string(), self.paths.len());
        self.paths.push(path.to_string());
        self.rects.push(rect);
    }

    pub fn rect(&self, path: &str) -> Option<Rect> {
        self.index.get(path).map(|&i| self.rects[i])
    }

    /// The files' boxes, in reading order.
    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    /// The first file whose tile ends below `y`, and its top.
    pub fn first_below(&self, y: f32) -> Option<(String, f32)> {
        let i = self.rects.iter().position(|r| r.y + r.height > y)?;
        Some((self.paths[i].clone(), self.rects[i].y))
    }

    /// The spots in the row `from` leads into, nearest to column `x`.
    fn nearest_in_row(&self, from: usize, x: f32) -> usize {
        let y = self.rects[from].y;
        let same = |i: &usize| (self.rects[*i].y - y).abs() < 1.0;
        let before = (0..from).rev().take_while(same);
        let after = (from..self.rects.len()).take_while(same);
        before
            .chain(after)
            .min_by(|&a, &b| {
                let off = |i: usize| (self.rects[i].centre() - x).abs();
                off(a).total_cmp(&off(b)).then(a.cmp(&b))
            })
            .unwrap_or(from)
    }

    /// Where `key` goes from `cursor`; `page` is the viewport's height.
    pub fn step(&self, key: Move, cursor: Option<usize>, page: f32) -> Option<usize> {
        let last = self.paths.len().checked_sub(1)?;
        let Some(at) = cursor.filter(|&c| c <= last) else {
            return Some(if key == Move::End { last } else { 0 });
        };
        let here = self.rects[at];
        let y_after = |y: f32| (at + 1..=last).find(|&i| self.rects[i].y > y);
        let y_before = |y: f32| (0..at).rev().find(|&i| self.rects[i].y < y);
        Some(match key {
            Move::Left => at.saturating_sub(1),
            Move::Right => (at + 1).min(last),
            Move::Home => 0,
            Move::End => last,
            Move::Down => {
                y_after(here.y + 1.0).map_or(at, |i| self.nearest_in_row(i, here.centre()))
            }
            Move::Up => {
                y_before(here.y - 1.0).map_or(at, |i| self.nearest_in_row(i, here.centre()))
            }
            Move::PageDown => {
                let i = y_after(here.y + page - here.height).unwrap_or(last);
                self.nearest_in_row(i, here.centre())
            }
            Move::PageUp => {
                let i = y_before(here.y - page + here.height).unwrap_or(0);
                self.nearest_in_row(i, here.centre())
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

impl Layout {
    /// Lays the cells out. `path_at` names a listed entry.
    pub fn build(
        cells: Vec<Cell>,
        groups: &Groups,
        path_at: impl Fn(usize) -> String,
        sizes: &Sizes,
        memory: &mut Memory,
    ) -> Self {
        let columns = sizes.columns.max(1);
        let metrics = Metrics {
            width: sizes.width,
            tile_width: sizes.item.width,
            image_middle: ITEM_BORDER + ITEM_PAD + sizes.item.image / 2.0,
        };
        memory.retain(|id| groups.get(id).is_some());
        let mut spots = Spots::default();
        let mut rows = Vec::with_capacity(cells.len().div_ceil(columns));
        let mut top = sizes.pad_y;
        for (r, row) in cells.chunks(columns).enumerate() {
            let mut open: Vec<&FileGroup> = Vec::new();
            let mut problem: Vec<Group> = Vec::new();
            for (column, cell) in row.iter().enumerate() {
                let rect = Rect {
                    x: sizes.cell_x(column),
                    y: top,
                    width: sizes.cell_width,
                    height: sizes.cell_height,
                };
                match cell {
                    Cell::Create => {}
                    Cell::Entry(pos) => spots.push(&path_at(*pos), rect),
                    Cell::Group { id, .. } => {
                        let Some(group) = groups.get(id) else {
                            continue;
                        };
                        if let Some(path) = group.path.as_deref().filter(|_| group.available) {
                            spots.push(path, rect);
                        }
                        if group.open {
                            open.push(group);
                            problem.push(linked(group, &rect, sizes));
                        }
                    }
                }
            }
            let band_top = top + sizes.pitch;
            let band = (!open.is_empty())
                .then(|| linked_tiles::lay_out(&problem, &metrics, memory))
                .filter(|band| !band.tiles.is_empty());
            if let Some(band) = &band {
                let mut tiles: Vec<_> = band.tiles.iter().collect();
                tiles.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
                for t in tiles {
                    let item = &open[t.group].items[t.item];
                    if let Some(path) = item.path.as_deref().filter(|_| item.available) {
                        spots.push(
                            path,
                            Rect {
                                x: t.x,
                                y: band_top + t.y,
                                width: t.width,
                                height: t.height,
                            },
                        );
                    }
                }
            }
            let bottom = band_top + band.as_ref().map_or(0.0, |b| b.height);
            rows.push(Row {
                top,
                first: r * columns,
                open: open.iter().map(|g| g.id.clone()).collect(),
                band,
                band_top,
                bottom,
            });
            top = bottom;
        }
        Self {
            cells,
            rows,
            height: top + sizes.pad_y,
            spots,
        }
    }

    pub fn spots(&self) -> &Spots {
        &self.spots
    }

    /// The rows that show between `y0` and `y1`.
    pub fn rows_between(&self, y0: f32, y1: f32) -> &[Row] {
        let from = self.rows.partition_point(|r| r.bottom < y0);
        let to = self.rows.partition_point(|r| r.top <= y1);
        &self.rows[from.min(to)..to]
    }

    pub fn row_cells(&self, row: &Row, columns: usize) -> &[Cell] {
        let end = (row.first + columns.max(1)).min(self.cells.len());
        &self.cells[row.first.min(end)..end]
    }
}

fn linked(group: &FileGroup, cell: &Rect, sizes: &Sizes) -> Group {
    let index: HashMap<&str, usize> = group
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.id.as_str(), i))
        .collect();
    Group {
        key: group.id.clone(),
        cover_x: cell.centre(),
        cover_bottom: sizes.cell_height - sizes.pitch,
        items: group
            .items
            .iter()
            .map(|item| Item {
                key: item.id.clone(),
                parents: item
                    .parents
                    .iter()
                    .filter_map(|p| index.get(p.as_str()).copied())
                    .collect(),
                height: sizes.item.height(item),
            })
            .collect(),
    }
}

#[cfg(test)]
#[path = "file_view_tests.rs"]
mod tests;
