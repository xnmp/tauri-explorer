//! Tiles Folder Peek panels (#1241): an open top-level folder shows its
//! contents in a panel, in a band below or above its grid row, or stacked
//! under the row as a last resort. Pure placement and sizing ported from
//! `domain/tile-panels.ts` (§9.1, §9.2). The ribbon outline routing (§9.4)
//! and panel motion are not ported: a panel is a rounded box under a tab.

use std::collections::HashMap;

/// A band member's column segment is at least this many columns wide.
pub const MIN_PANEL_COLUMNS: usize = 3;
pub const PANEL_INSET: f32 = 12.0;
/// Whitespace between a band and its row, and after a band.
pub const BAND_GAP: f32 = 12.0;
/// A stacked panel's label, and the whitespace above it.
pub const STACKED_LABEL_HEIGHT: f32 = 30.0;
pub const STACKED_MARGIN: f32 = STACKED_LABEL_HEIGHT + 16.0;
/// Panel padding: 8px each side plus an 8px scrollbar; vertical near/far.
pub const PANEL_PAD_X: f32 = 24.0;
pub const PANEL_PAD_NEAR: f32 = 8.0;
pub const PANEL_PAD_FAR: f32 = 12.0;
pub const PANEL_PAD_Y: f32 = PANEL_PAD_NEAR + PANEL_PAD_FAR;
/// Default preferred height in tile rows (plus padding).
pub const PANEL_DEFAULT_ROWS: f32 = 3.5;
pub const R_PANEL: f32 = 10.0;
/// A tab this close to a panel side snaps flush with it.
pub const TAB_SNAP: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BandSide {
    Above,
    Below,
    Stacked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
}

/// `splitColumns`: one contiguous segment per parent column, each holding
/// its parent and at least `min_width` wide; boundaries at the midpoint
/// between parents where feasible. `None` when no such split exists.
pub fn split_columns(parents: &[usize], columns: usize, min_width: usize) -> Option<Vec<Segment>> {
    if parents.is_empty() {
        return Some(Vec::new());
    }
    let c = columns;
    let min = min_width.max(1);
    let mut p = parents.to_vec();
    p.sort_unstable();
    if c < 1
        || p.iter()
            .enumerate()
            .any(|(i, &col)| col >= c || (i > 0 && col == p[i - 1]))
    {
        return None;
    }
    let k = p.len();
    // latest[i]: the largest start of segment i from which i..k-1 still fit.
    let mut latest = vec![0isize; k];
    latest[k - 1] = (p[k - 1] as isize).min(c as isize - min as isize);
    for i in (0..k - 1).rev() {
        latest[i] = if latest[i + 1] > p[i] as isize {
            (p[i] as isize).min(latest[i + 1] - min as isize)
        } else {
            -1
        };
    }
    if latest[0] < 0 {
        return None;
    }
    let mut starts = vec![0isize];
    for i in 0..k - 1 {
        let lo = (p[i] as isize + 1).max(starts[i] + min as isize);
        let mid = ((p[i] + p[i + 1]) / 2) as isize + 1;
        starts.push(latest[i + 1].min(lo.max(mid)));
    }
    Some(
        starts
            .iter()
            .enumerate()
            .map(|(i, &start)| Segment {
                start: start as usize,
                end: if i + 1 < k {
                    starts[i + 1] as usize - 1
                } else {
                    c - 1
                },
            })
            .collect(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelPlacement {
    pub path: String,
    pub row: usize,
    pub col: usize,
    pub side: BandSide,
}

fn side_feasible(
    placed: &[PanelPlacement],
    row: usize,
    side: BandSide,
    col: usize,
    c: usize,
) -> bool {
    if side == BandSide::Stacked {
        return true;
    }
    let mut cols: Vec<usize> = placed
        .iter()
        .filter(|p| p.row == row && p.side == side)
        .map(|p| p.col)
        .collect();
    cols.push(col);
    split_columns(&cols, c, MIN_PANEL_COLUMNS).is_some()
}

/// Where a newly opened folder at (`row`, `col`) goes: below, else above,
/// else stacked.
pub fn choose_side(placed: &[PanelPlacement], row: usize, col: usize, columns: usize) -> BandSide {
    for side in [BandSide::Below, BandSide::Above] {
        if side_feasible(placed, row, side, col, columns) {
            return side;
        }
    }
    BandSide::Stacked
}

/// `placePanels`: every open folder (path, grid index) in opening order.
/// A remembered side is kept while its band stays feasible, so opening
/// never moves an existing panel.
pub fn place_panels(
    open: &[(String, usize)],
    columns: usize,
    remembered: &HashMap<String, BandSide>,
) -> Vec<PanelPlacement> {
    if columns < 1 {
        return Vec::new();
    }
    let mut placed: Vec<PanelPlacement> = Vec::new();
    for (path, index) in open {
        if placed.iter().any(|p| &p.path == path) {
            continue;
        }
        let (row, col) = (index / columns, index % columns);
        let side = match remembered.get(path) {
            Some(&kept) if side_feasible(&placed, row, kept, col, columns) => kept,
            _ => choose_side(&placed, row, col, columns),
        };
        placed.push(PanelPlacement {
            path: path.clone(),
            row,
            col,
            side,
        });
    }
    placed
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Band {
    pub row: usize,
    pub side: BandSide,
    /// By column (one member when stacked).
    pub members: Vec<PanelPlacement>,
    pub segments: Vec<Segment>,
}

/// `computeBands`: per row, in vertical order [above] [row] [below]
/// [stacked, in opening order].
pub fn compute_bands(placements: &[PanelPlacement], columns: usize) -> Vec<Band> {
    let c = columns.max(1);
    let mut rows: Vec<usize> = placements.iter().map(|p| p.row).collect();
    rows.sort_unstable();
    rows.dedup();
    let stacked = |p: &PanelPlacement| Band {
        row: p.row,
        side: BandSide::Stacked,
        members: vec![p.clone()],
        segments: vec![Segment {
            start: 0,
            end: c - 1,
        }],
    };
    let mut bands = Vec::new();
    for row in rows {
        let mut extra = Vec::new();
        for side in [BandSide::Above, BandSide::Below] {
            let mut members: Vec<PanelPlacement> = placements
                .iter()
                .filter(|p| p.row == row && p.side == side)
                .cloned()
                .collect();
            if members.is_empty() {
                continue;
            }
            members.sort_by_key(|m| m.col);
            let cols: Vec<usize> = members.iter().map(|m| m.col).collect();
            match split_columns(&cols, c, MIN_PANEL_COLUMNS) {
                Some(segments) => bands.push(Band {
                    row,
                    side,
                    members,
                    segments,
                }),
                None => extra.extend(members),
            }
        }
        for p in placements
            .iter()
            .filter(|p| p.row == row && p.side == BandSide::Stacked)
        {
            bands.push(stacked(p));
        }
        bands.extend(extra.iter().map(stacked));
    }
    bands
}

/// One tile row's geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowMetrics {
    pub columns: usize,
    /// The grid's content width.
    pub width: f32,
    pub gap: f32,
    pub tile_height: f32,
}

/// A grid cell's x extent.
pub fn cell_x(col: usize, m: &RowMetrics) -> (f32, f32) {
    let c = m.columns.max(1) as f32;
    let w = ((m.width - (c - 1.0) * m.gap) / c).max(0.0);
    let x0 = col as f32 * (w + m.gap);
    (x0, x0 + w)
}

fn tab_inset(gap: f32) -> f32 {
    ((4.0 - gap) / 2.0).max(0.0)
}

/// A parent tile's tab: its cell, inset.
pub fn tab_x(col: usize, m: &RowMetrics) -> (f32, f32) {
    let (x0, x1) = cell_x(col, m);
    let inset = tab_inset(m.gap);
    (x0 + inset, x1 - inset)
}

/// A member's usable x range.
pub fn segment_x(segment: Segment, col: usize, m: &RowMetrics) -> (f32, f32) {
    let c = m.columns.max(1);
    let inset = tab_inset(m.gap);
    let first = cell_x(segment.start, m);
    let last = cell_x(segment.end, m);
    let x0 = if segment.start == 0 || col == segment.start {
        first.0 + inset
    } else {
        first.0 - m.gap / 2.0 + PANEL_INSET
    };
    let x1 = if segment.end == c - 1 || col == segment.end {
        last.1 - inset
    } else {
        last.1 + m.gap / 2.0 - PANEL_INSET
    };
    (x0, x1.max(x0))
}

/// `panelGridColumns`: rows = max(1, round(sqrt(n/2.5))), cols =
/// min(fits, max(2, ceil(n/rows))).
pub fn panel_grid_columns(count: usize, max_width: f32, track: f32) -> usize {
    let rows = ((count as f32 / 2.5).sqrt().round() as usize).max(1);
    let fits = (((max_width - PANEL_PAD_X) / track.max(1.0))
        .floor()
        .max(1.0)) as usize;
    fits.min(count.div_ceil(rows).max(2))
}

/// A panel's x, width, grid columns and track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelX {
    pub x0: f32,
    pub width: f32,
    pub cols: usize,
    pub track: f32,
}

/// `panelX`: sized for its grid (at least its tab's width), centred under
/// its tab, clamped to the segment and snapped flush to a close tab side.
pub fn panel_x(count: usize, segment: (f32, f32), tab: (f32, f32), tile_track: f32) -> PanelX {
    let max_width = (segment.1 - segment.0).max(0.0);
    let track = tile_track.min(max_width - PANEL_PAD_X).max(1.0);
    let cols = panel_grid_columns(count, max_width, track);
    let width = max_width.min((cols as f32 * track + PANEL_PAD_X).max(tab.1 - tab.0));
    let clamp = |x: f32| x.max(segment.0).min(segment.1 - width);
    let mut x0 = clamp((tab.0 + tab.1 - width) / 2.0);
    if tab.0 - x0 < TAB_SNAP {
        x0 = tab.0;
    } else if x0 + width - tab.1 < TAB_SNAP {
        x0 = tab.1 - width;
    }
    PanelX {
        x0: clamp(x0),
        width,
        cols,
        track,
    }
}

/// Content rows: at least one (a status label or a pending listing).
pub fn panel_content_rows(count: usize, cols: usize) -> usize {
    count.div_ceil(cols.max(1)).max(1)
}

/// One tile row up to 70% of the scrollport.
pub fn height_bounds(row_height: f32, viewport_height: f32) -> (f32, f32) {
    let min = row_height + PANEL_PAD_Y;
    let viewport = if viewport_height.is_finite() {
        viewport_height
    } else {
        0.0
    };
    (min, min.max((0.7 * viewport).round()))
}

/// Default preferred height: min(panel width, 3.5 tile rows + padding).
pub fn default_height(width: f32, row_height: f32) -> f32 {
    width.min(PANEL_DEFAULT_ROWS * row_height + PANEL_PAD_Y)
}

/// Band height: max over members of min(preferred, content), clamped.
pub fn band_height(members: &[(f32, f32)], bounds: (f32, f32)) -> f32 {
    let wanted = members
        .iter()
        .map(|&(preferred, content)| {
            let p = if preferred.is_finite() {
                preferred
            } else {
                bounds.0
            };
            p.min(content)
        })
        .fold(bounds.0, f32::max);
    wanted.min(bounds.1)
}

/// `clampPreferredHeight`: the preferred height a grip drag sets, clamped
/// to the bounds and the band's largest content, so a remembered height is
/// always one it can show.
pub fn clamp_preferred_height(height: f32, max_content: f32, bounds: (f32, f32)) -> f32 {
    let top = bounds.0.max(bounds.1.min(max_content));
    let h = if height.is_nan() { bounds.0 } else { height };
    top.min(bounds.0.max(h)).round()
}

/// A grip's band: its side, settled height and tallest member's content
/// (`gripRange`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GripRange {
    pub side: BandSide,
    pub height: f32,
    pub content: f32,
}

impl GripRange {
    /// The band height a drag reaches `dy` design px from the grip: the
    /// far edge moves away from the parent to grow (down below it, up
    /// above it).
    pub fn drag(&self, dy: f32, bounds: (f32, f32)) -> f32 {
        let direction = if self.side == BandSide::Above {
            -1.0
        } else {
            1.0
        };
        clamp_preferred_height(self.height + direction * dy, self.content, bounds)
    }

    /// `gripKeyHeight`: an arrow moves the far edge one tile row (away from
    /// the parent grows: Down below it, Up above it), Home and End set the
    /// least and most the band can show.
    pub fn after_key(
        &self,
        key: crate::domain::list_flow::GripKey,
        row_height: f32,
        bounds: (f32, f32),
    ) -> f32 {
        use crate::domain::list_flow::GripKey;
        let grow = if self.side == BandSide::Above {
            GripKey::Up
        } else {
            GripKey::Down
        };
        let wanted = match key {
            GripKey::Home => bounds.0,
            GripKey::End => f32::INFINITY,
            k if k == grow => self.height + row_height,
            _ => self.height - row_height,
        };
        clamp_preferred_height(wanted, self.content, bounds)
    }
}

/// A stacked panel's label is at least this wide.
pub const STACKED_LABEL_MIN_WIDTH: f32 = 240.0;

/// `stackedLabelX`: the label above a stacked panel, under its tab when it
/// fits, snapped flush to a close panel side.
pub fn stacked_label_x(panel_x0: f32, panel_width: f32, tab: (f32, f32)) -> (f32, f32) {
    let width = panel_width.min((tab.1 - tab.0).max(STACKED_LABEL_MIN_WIDTH));
    let mut left = (panel_width - width).min((tab.0 - panel_x0).max(0.0));
    if left < TAB_SNAP {
        left = 0.0;
    } else if panel_width - left - width < TAB_SNAP {
        left = panel_width - width;
    }
    (panel_x0 + left, width)
}

/// The top padding of a panel's grid: an above panel's grip side is its top.
pub fn panel_pad_top(side: BandSide) -> f32 {
    if side == BandSide::Above {
        PANEL_PAD_FAR
    } else {
        PANEL_PAD_NEAR
    }
}

/// An open folder's panel content: its entries (grid positions) or a
/// Loading/Empty/Error message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelSource {
    pub path: String,
    /// The folder's index among the top-level tiles.
    pub index: usize,
    pub entries: Vec<usize>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelSpec {
    pub path: String,
    pub row: usize,
    pub col: usize,
    pub side: BandSide,
    pub entries: Vec<usize>,
    pub message: Option<String>,
    pub cols: usize,
    pub track: f32,
    pub content_rows: usize,
    pub content_height: f32,
}

/// A laid-out panel, relative to its row group.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelBox {
    pub path: String,
    pub side: BandSide,
    pub col: usize,
    pub x0: f32,
    pub width: f32,
    pub top: f32,
    pub height: f32,
    /// A stacked panel's label (x0, width), above the box.
    pub label: Option<(f32, f32)>,
}

/// One grid row with its bands, computed, never measured.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupGeometry {
    pub height: f32,
    /// The tile row's top within the group.
    pub row_top: f32,
    pub boxes: Vec<PanelBox>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryLocation {
    Grid {
        group: usize,
        col: usize,
    },
    Panel {
        path: String,
        group: usize,
        offset: usize,
    },
}

/// `TilePanelModel`: the top-level grid, every open folder's panel and the
/// vertical layout, shared by rendering, reveal and keyboard moves.
#[derive(Debug, Clone, PartialEq)]
pub struct TileModel {
    pub metrics: RowMetrics,
    /// Tile row pitch (tile plus gap); a panel's grid uses the same.
    pub row_height: f32,
    pub top: Vec<usize>,
    pub panels: HashMap<String, PanelSpec>,
    pub geometry: Vec<GroupGeometry>,
    /// Group tops (prefix sums), one more than groups.
    pub offsets: Vec<f32>,
    pub location: HashMap<usize, EntryLocation>,
    /// A band's height range (`panelHeightBounds`).
    pub bounds: (f32, f32),
}

/// A panel's x0, width and (stacked) label x0/width.
type PanelXs = (f32, f32, Option<(f32, f32)>);

/// Inputs that are not the rows themselves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileInput {
    pub columns: usize,
    pub width: f32,
    pub gap: f32,
    pub tile_height: f32,
    pub viewport_height: f32,
}

/// `buildTilePanelModel` (without ribbon detours): `sources` in opening
/// order; `remembered` sides and `preferred` heights from the session.
pub fn build_model(
    top: Vec<usize>,
    sources: &[PanelSource],
    input: TileInput,
    remembered: &HashMap<String, BandSide>,
    preferred: &HashMap<String, f32>,
) -> TileModel {
    let c = input.columns.max(1);
    let metrics = RowMetrics {
        columns: c,
        width: input.width.max(0.0),
        gap: input.gap.max(0.0),
        tile_height: input.tile_height.max(0.0),
    };
    let row_height = (metrics.tile_height + metrics.gap).max(1.0);
    let (cx0, cx1) = cell_x(0, &metrics);
    let tile_track = cx1 - cx0 + metrics.gap;
    let bounds = height_bounds(row_height, input.viewport_height);
    let requests: Vec<(String, usize)> =
        sources.iter().map(|s| (s.path.clone(), s.index)).collect();
    let placements = place_panels(&requests, c, remembered);
    let bands = compute_bands(&placements, c);
    let mut panels = HashMap::new();
    // Per panel: x0, width and a stacked panel's label.
    let mut xs: HashMap<String, PanelXs> = HashMap::new();
    for band in &bands {
        for (i, member) in band.members.iter().enumerate() {
            let Some(source) = sources.iter().find(|s| s.path == member.path) else {
                continue;
            };
            let tab = tab_x(member.col, &metrics);
            let count = source.entries.len();
            let x = panel_x(
                count,
                segment_x(band.segments[i], member.col, &metrics),
                tab,
                tile_track,
            );
            let content_rows = panel_content_rows(count, x.cols);
            panels.insert(
                member.path.clone(),
                PanelSpec {
                    path: member.path.clone(),
                    row: member.row,
                    col: member.col,
                    side: band.side,
                    entries: source.entries.clone(),
                    message: source.message.clone(),
                    cols: x.cols,
                    track: x.track,
                    content_rows,
                    content_height: content_rows as f32 * row_height + PANEL_PAD_Y,
                },
            );
            let label =
                (band.side == BandSide::Stacked).then(|| stacked_label_x(x.x0, x.width, tab));
            xs.insert(member.path.clone(), (x.x0, x.width, label));
        }
    }
    let groups = top.len().div_ceil(c);
    let mut geometry = Vec::with_capacity(groups);
    let mut previous_trailing = metrics.gap;
    for g in 0..groups {
        let row_bands: Vec<&Band> = bands.iter().filter(|b| b.row == g).collect();
        let height_of = |band: &Band| {
            let members: Vec<(f32, f32)> = band
                .members
                .iter()
                .filter_map(|p| {
                    let spec = panels.get(&p.path)?;
                    let width = xs.get(&p.path)?.1;
                    let wanted = preferred
                        .get(&p.path)
                        .copied()
                        .unwrap_or_else(|| default_height(width, row_height));
                    Some((wanted, spec.content_height))
                })
                .collect();
            band_height(&members, bounds)
        };
        let mut boxes = Vec::new();
        let mut place = |band: &Band, top: f32, height: f32| {
            for p in &band.members {
                let (Some(spec), Some(&(x0, width, label))) =
                    (panels.get(&p.path), xs.get(&p.path))
                else {
                    continue;
                };
                let panel_height = height.min(spec.content_height);
                boxes.push(PanelBox {
                    path: p.path.clone(),
                    side: band.side,
                    col: p.col,
                    x0,
                    width,
                    top: if band.side == BandSide::Above {
                        top + height - panel_height
                    } else {
                        top
                    },
                    height: panel_height,
                    label,
                });
            }
        };
        let row_top = match row_bands.iter().find(|b| b.side == BandSide::Above) {
            Some(above) => {
                let height = height_of(above);
                let top = (BAND_GAP - previous_trailing).max(0.0);
                place(above, top, height);
                top + height + BAND_GAP
            }
            None => 0.0,
        };
        let mut y = row_top + metrics.tile_height;
        let mut trailing = metrics.gap;
        let after = row_bands
            .iter()
            .filter(|b| b.side == BandSide::Below)
            .chain(row_bands.iter().filter(|b| b.side == BandSide::Stacked));
        for band in after {
            let height = height_of(band);
            let margin = if band.side == BandSide::Stacked {
                STACKED_MARGIN
            } else {
                BAND_GAP
            };
            let top = y + trailing.max(margin);
            place(band, top, height);
            y = top + height;
            trailing = BAND_GAP;
        }
        geometry.push(GroupGeometry {
            height: y + trailing,
            row_top,
            boxes,
        });
        previous_trailing = trailing;
    }
    let mut offsets = Vec::with_capacity(geometry.len() + 1);
    offsets.push(0.0);
    for g in &geometry {
        offsets.push(offsets.last().copied().unwrap_or(0.0) + g.height.max(0.0));
    }
    let mut location = HashMap::new();
    for (i, &entry) in top.iter().enumerate() {
        location.insert(
            entry,
            EntryLocation::Grid {
                group: i / c,
                col: i % c,
            },
        );
    }
    for spec in panels.values() {
        for (offset, &entry) in spec.entries.iter().enumerate() {
            location.insert(
                entry,
                EntryLocation::Panel {
                    path: spec.path.clone(),
                    group: spec.row,
                    offset,
                },
            );
        }
    }
    TileModel {
        metrics,
        row_height,
        top,
        panels,
        geometry,
        offsets,
        location,
        bounds,
    }
}

/// A rectangle in scroll-content coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

impl Rect {
    fn centre(&self) -> (f32, f32) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }
}

impl TileModel {
    pub fn panel_box(&self, path: &str) -> Option<(usize, &PanelBox)> {
        let spec = self.panels.get(path)?;
        let b = self
            .geometry
            .get(spec.row)?
            .boxes
            .iter()
            .find(|b| b.path == path)?;
        Some((spec.row, b))
    }

    /// The panels sharing `path`'s band (its row and side), `path` included.
    pub fn band_members(&self, path: &str) -> Vec<&str> {
        let Some(spec) = self.panels.get(path) else {
            return Vec::new();
        };
        let mut members: Vec<&str> = self
            .panels
            .values()
            .filter(|p| p.row == spec.row && p.side == spec.side)
            .map(|p| p.path.as_str())
            .collect();
        members.sort_unstable();
        members
    }

    /// `gripRange`: an open panel's band, for its grip.
    pub fn grip_range(&self, path: &str) -> Option<GripRange> {
        let (group, b) = self.panel_box(path)?;
        let members = self.band_members(path);
        let boxes = &self.geometry.get(group)?.boxes;
        let height = boxes
            .iter()
            .filter(|x| members.contains(&x.path.as_str()))
            .map(|x| x.height)
            .fold(0.0, f32::max);
        let content = members
            .iter()
            .filter_map(|m| self.panels.get(*m))
            .map(|p| p.content_height)
            .fold(0.0, f32::max);
        Some(GripRange {
            side: b.side,
            height,
            content,
        })
    }

    /// The x inset that centres a panel's grid in its box.
    pub fn panel_inset(spec: &PanelSpec, b: &PanelBox) -> f32 {
        ((b.width - PANEL_PAD_X - spec.cols as f32 * spec.track) / 2.0).max(0.0)
    }

    /// `panelItemRect`: a panel item, scrolled within its panel.
    pub fn panel_item_rect(&self, path: &str, offset: usize, scroll_top: f32) -> Option<Rect> {
        let spec = self.panels.get(path)?;
        let (group, b) = self.panel_box(path)?;
        let cols = spec.cols.max(1);
        let (row, col) = (offset / cols, offset % cols);
        let x0 = b.x0 + PANEL_PAD_NEAR + Self::panel_inset(spec, b) + col as f32 * spec.track;
        let y0 = self.offsets[group] + b.top + panel_pad_top(b.side) + row as f32 * self.row_height
            - scroll_top;
        Some(Rect {
            x0,
            x1: x0 + spec.track,
            y0,
            y1: y0 + self.row_height,
        })
    }

    pub fn grid_rect(&self, group: usize, col: usize) -> Rect {
        let (x0, x1) = cell_x(col, &self.metrics);
        let y0 = self.offsets[group] + self.geometry[group].row_top;
        Rect {
            x0,
            x1,
            y0,
            y1: y0 + self.metrics.tile_height,
        }
    }

    /// `panelMoreCount`: items below a panel's visible area.
    pub fn panel_more_count(&self, path: &str, scroll_top: f32) -> usize {
        let (Some(spec), Some((_, b))) = (self.panels.get(path), self.panel_box(path)) else {
            return 0;
        };
        let max = (spec.content_height - b.height).max(0.0);
        let top = scroll_top.clamp(0.0, max);
        if max - top <= 1.0 {
            return 0;
        }
        let bottom = top + b.height.max(0.0) - panel_pad_top(b.side);
        let first_below = ((bottom / self.row_height - 0.5).floor() + 1.0).max(0.0) as usize;
        spec.entries
            .len()
            .saturating_sub(first_below * spec.cols.max(1))
    }

    /// The scroll top that shows panel content row `row`, moving minimally.
    pub fn panel_reveal_top(&self, path: &str, row: usize, scroll_top: f32) -> f32 {
        let (Some(spec), Some((_, b))) = (self.panels.get(path), self.panel_box(path)) else {
            return 0.0;
        };
        let max = (spec.content_height - b.height).max(0.0);
        let pad = panel_pad_top(b.side);
        let y0 = pad + row as f32 * self.row_height;
        let current = scroll_top.clamp(0.0, max);
        let far = if b.side == BandSide::Above {
            PANEL_PAD_NEAR
        } else {
            PANEL_PAD_FAR
        };
        let target = if y0 - pad < current {
            y0 - pad
        } else if y0 + self.row_height > current + b.height {
            y0 + self.row_height - b.height + far
        } else {
            current
        };
        target.clamp(0.0, max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrow {
    Up,
    Down,
    Left,
    Right,
}

/// `nearestInDirection`: the closest candidate whose centre lies in the
/// arrow's direction, preferring those overlapping the cursor across it.
pub fn nearest_in_direction(
    from: Rect,
    pool: &[(usize, Rect)],
    key: Arrow,
    overlap_only: bool,
) -> Option<usize> {
    let (cx, cy) = from.centre();
    let vertical = matches!(key, Arrow::Up | Arrow::Down);
    let sign = if matches!(key, Arrow::Down | Arrow::Right) {
        1.0
    } else {
        -1.0
    };
    let mut best: Option<(usize, bool, f32, f32, f32)> = None;
    for &(entry, rect) in pool {
        let (px, py) = rect.centre();
        let along = sign * if vertical { py - cy } else { px - cx };
        if along <= 0.5 {
            continue;
        }
        let cross = if vertical {
            (px - cx).abs()
        } else {
            (py - cy).abs()
        };
        let overlap = if vertical {
            from.x1.min(rect.x1) - from.x0.max(rect.x0) > 0.0
        } else {
            from.y1.min(rect.y1) - from.y0.max(rect.y0) > 0.0
        };
        if overlap_only && !overlap {
            continue;
        }
        let distance = along.hypot(cross);
        let better = match best {
            None => true,
            Some((_, b_overlap, b_along, b_cross, b_distance)) => {
                if overlap != b_overlap {
                    overlap
                } else if overlap {
                    if along != b_along {
                        along < b_along
                    } else {
                        cross < b_cross
                    }
                } else {
                    distance < b_distance
                }
            }
        };
        if better {
            best = Some((entry, overlap, along, cross, distance));
        }
    }
    best.map(|b| b.0)
}

/// `panelStep`: an arrow within a panel's grid, `None` at its edge.
pub fn panel_step(count: usize, cols: usize, offset: usize, key: Arrow) -> Option<usize> {
    let cols = cols.max(1);
    let (row, col) = (offset / cols, offset % cols);
    let last_row = count.saturating_sub(1) / cols;
    match key {
        Arrow::Left => (col > 0).then(|| offset - 1),
        Arrow::Right => (col < cols - 1 && offset + 1 < count).then(|| offset + 1),
        Arrow::Up => (row > 0).then(|| offset - cols),
        Arrow::Down => (row < last_row).then(|| (offset + cols).min(count - 1)),
    }
}

/// Keys `resolve_tile_move` handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileKey {
    Arrow(Arrow),
    PageUp,
    PageDown,
    Home,
    End,
}

/// `resolveTileMove`: arrows move spatially over grid tiles and visible
/// panel items; inside a panel they walk its grid first. Ctrl+Home/End go
/// to the first/last top-level tile; PageUp/Down move ten rows within the
/// cursor's level. `None` when the key does nothing here.
pub fn resolve_tile_move(
    model: &TileModel,
    key: TileKey,
    ctrl: bool,
    cursor: Option<usize>,
    panel_scroll: &dyn Fn(&str) -> f32,
) -> Option<usize> {
    let first = *model.top.first()?;
    let last = *model.top.last()?;
    if matches!(key, TileKey::Home | TileKey::End) {
        return ctrl.then_some(if key == TileKey::Home { first } else { last });
    }
    if ctrl && !matches!(key, TileKey::Arrow(_)) {
        return None;
    }
    let Some(at) = cursor.and_then(|c| model.location.get(&c)) else {
        return Some(first);
    };
    let cursor = cursor?;
    let (level, position, columns): (&[usize], usize, usize) = match at {
        EntryLocation::Panel { path, offset, .. } => {
            let spec = model.panels.get(path)?;
            (&spec.entries, *offset, spec.cols)
        }
        EntryLocation::Grid { .. } => (
            &model.top,
            model.top.iter().position(|&e| e == cursor)?,
            model.metrics.columns,
        ),
    };
    let arrow = match key {
        TileKey::Arrow(a) => a,
        TileKey::PageUp | TileKey::PageDown => {
            let page = crate::domain::navigation::PAGE_LINES * columns.max(1);
            let target = if key == TileKey::PageDown {
                (position + page).min(level.len().saturating_sub(1))
            } else {
                position.saturating_sub(page)
            };
            return level.get(target).copied();
        }
        TileKey::Home | TileKey::End => unreachable!("handled above"),
    };
    let (group, from, exclude) = match at {
        EntryLocation::Panel {
            path,
            group,
            offset,
        } => {
            let spec = model.panels.get(path)?;
            if let Some(inside) = panel_step(spec.entries.len(), spec.cols, *offset, arrow) {
                return spec.entries.get(inside).copied();
            }
            let rect = model.panel_item_rect(path, *offset, panel_scroll(path))?;
            (*group, rect, Some(path.as_str()))
        }
        EntryLocation::Grid { group, col } => (*group, model.grid_rect(*group, *col), None),
    };
    let c = model.metrics.columns.max(1);
    let mut pool = Vec::new();
    for g in group.saturating_sub(1)..=(group + 1).min(model.geometry.len().saturating_sub(1)) {
        for (i, &entry) in model.top.iter().enumerate().skip(g * c).take(c) {
            pool.push((entry, model.grid_rect(g, i % c)));
        }
        for b in &model.geometry[g].boxes {
            if Some(b.path.as_str()) == exclude {
                continue;
            }
            let Some(spec) = model.panels.get(&b.path) else {
                continue;
            };
            let view_top = model.offsets[g] + b.top;
            let view_bottom = view_top + b.height;
            let scroll = panel_scroll(&b.path);
            for (offset, &entry) in spec.entries.iter().enumerate() {
                if let Some(rect) = model.panel_item_rect(&b.path, offset, scroll) {
                    let mid = (rect.y0 + rect.y1) / 2.0;
                    if mid >= view_top && mid <= view_bottom {
                        pool.push((entry, rect));
                    }
                }
            }
        }
    }
    pool.retain(|(e, _)| *e != cursor);
    let horizontal = matches!(arrow, Arrow::Left | Arrow::Right);
    let spatial = nearest_in_direction(from, &pool, arrow, horizontal);
    if spatial.is_some() || !horizontal {
        return spatial;
    }
    let next = if arrow == Arrow::Right {
        position.checked_add(1)
    } else {
        position.checked_sub(1)
    }?;
    level.get(next).copied()
}

/// `panelFades`: which edges of a panel of `height` fade, its `content`
/// scrolled to `scroll_top` (an edge with tiles scrolled past it).
pub fn panel_fades(content: f32, height: f32, scroll_top: f32) -> (bool, bool) {
    let max = (content - height.max(0.0)).max(0.0);
    let top = if scroll_top.is_finite() {
        scroll_top.clamp(0.0, max)
    } else {
        0.0
    };
    (top > 1.0, max - top > 1.0)
}

#[cfg(test)]
mod tests {

    #[test]
    fn grip_keys_move_the_far_edge_one_row_and_jump_to_the_bounds() {
        use crate::domain::list_flow::GripKey;
        let below = GripRange {
            side: BandSide::Below,
            height: 200.0,
            content: 600.0,
        };
        let bounds = (110.0, 500.0);
        assert_eq!(below.after_key(GripKey::Down, 100.0, bounds), 300.0);
        assert_eq!(
            below.after_key(GripKey::Up, 100.0, bounds),
            110.0,
            "the least"
        );
        assert_eq!(below.after_key(GripKey::Home, 100.0, bounds), 110.0);
        assert_eq!(below.after_key(GripKey::End, 100.0, bounds), 500.0);
        // Above its parent the far edge is the top: Up grows.
        let above = GripRange {
            side: BandSide::Above,
            ..below
        };
        assert_eq!(above.after_key(GripKey::Up, 100.0, bounds), 300.0);
        assert_eq!(above.after_key(GripKey::Down, 100.0, bounds), 110.0);
        // End stops at the tallest member's content.
        let short = GripRange {
            content: 250.0,
            ..below
        };
        assert_eq!(short.after_key(GripKey::End, 100.0, bounds), 250.0);
    }
    use super::*;

    #[test]
    fn split_gives_each_parent_a_wide_enough_segment() {
        assert_eq!(
            split_columns(&[1], 6, 3),
            Some(vec![Segment { start: 0, end: 5 }])
        );
        assert_eq!(
            split_columns(&[0, 5], 6, 3),
            Some(vec![
                Segment { start: 0, end: 2 },
                Segment { start: 3, end: 5 }
            ])
        );
        assert_eq!(
            split_columns(&[0, 1], 6, 3),
            None,
            "adjacent parents cannot both get 3 columns holding them"
        );
        assert_eq!(split_columns(&[0, 3], 5, 3), None);
        assert_eq!(split_columns(&[7], 6, 3), None);
        assert_eq!(split_columns(&[], 6, 3), Some(vec![]));
    }

    #[test]
    fn opens_below_then_above_then_stacked_and_never_moves_existing_panels() {
        let c = 6;
        let mut remembered = HashMap::new();
        let mut open = vec![("/a".to_string(), 0)];
        let placed = place_panels(&open, c, &remembered);
        assert_eq!(placed[0].side, BandSide::Below);
        remembered.extend(placed.iter().map(|p| (p.path.clone(), p.side)));
        open.push(("/b".to_string(), 1));
        let placed = place_panels(&open, c, &remembered);
        assert_eq!(placed[1].side, BandSide::Above, "below is full beside a");
        remembered.extend(placed.iter().map(|p| (p.path.clone(), p.side)));
        open.push(("/c".to_string(), 2));
        let placed = place_panels(&open, c, &remembered);
        assert_eq!(
            placed.iter().map(|p| p.side).collect::<Vec<_>>(),
            [BandSide::Below, BandSide::Above, BandSide::Stacked]
        );
        open.push(("/d".to_string(), 5));
        let placed = place_panels(&open, c, &remembered);
        assert_eq!(
            placed[3].side,
            BandSide::Below,
            "far enough to share the band"
        );
        let bands = compute_bands(&placed, c);
        let order: Vec<(BandSide, usize)> =
            bands.iter().map(|b| (b.side, b.members.len())).collect();
        assert_eq!(
            order,
            [
                (BandSide::Above, 1),
                (BandSide::Below, 2),
                (BandSide::Stacked, 1)
            ]
        );
        assert_eq!(
            bands[1].segments,
            [Segment { start: 0, end: 2 }, Segment { start: 3, end: 5 }]
        );
    }

    #[test]
    fn a_remembered_side_survives_a_column_change_while_feasible() {
        let mut remembered = HashMap::new();
        remembered.insert("/a".to_string(), BandSide::Above);
        let placed = place_panels(&[("/a".to_string(), 7)], 4, &remembered);
        assert_eq!(
            (placed[0].row, placed[0].col, placed[0].side),
            (1, 3, BandSide::Above)
        );
    }

    #[test]
    fn panel_sizing() {
        assert_eq!(panel_grid_columns(6, 1000.0, 86.0), 3);
        assert_eq!(panel_grid_columns(9, 1000.0, 86.0), 5);
        assert_eq!(panel_grid_columns(14, 1000.0, 86.0), 7);
        assert_eq!(panel_grid_columns(14, 300.0, 86.0), 3, "limited by width");
        assert_eq!(panel_grid_columns(0, 1000.0, 86.0), 2);
        assert_eq!(panel_content_rows(0, 3), 1);
        assert_eq!(panel_content_rows(7, 3), 3);
        let m = RowMetrics {
            columns: 4,
            width: 400.0,
            gap: 2.0,
            tile_height: 100.0,
        };
        assert_eq!(cell_x(1, &m), (100.5, 199.0));
        let px = panel_x(
            6,
            segment_x(Segment { start: 0, end: 3 }, 1, &m),
            tab_x(1, &m),
            100.5,
        );
        assert!(px.x0 >= 0.0 && px.x0 + px.width <= 400.0);
        assert_eq!(px.cols, 3);
        let bounds = height_bounds(102.0, 1000.0);
        assert_eq!(bounds, (122.0, 700.0));
        assert_eq!(
            band_height(&[(300.0, 150.0), (200.0, 900.0)], bounds),
            200.0
        );
        assert_eq!(band_height(&[(f32::NAN, 50.0)], bounds), 122.0);
        assert_eq!(default_height(1000.0, 102.0), 3.5 * 102.0 + PANEL_PAD_Y);
    }

    fn input(columns: usize) -> TileInput {
        TileInput {
            columns,
            width: columns as f32 * 84.0 + (columns - 1) as f32 * 2.0,
            gap: 2.0,
            tile_height: 95.0,
            viewport_height: 800.0,
        }
    }

    fn source(path: &str, index: usize, entries: std::ops::Range<usize>) -> PanelSource {
        PanelSource {
            path: path.into(),
            index,
            entries: entries.collect(),
            message: None,
        }
    }

    #[test]
    fn an_open_folder_gets_a_panel_below_its_row_and_its_children_live_there() {
        // Top tiles are entries 0..12 except the folder's children 2..6.
        let top: Vec<usize> = (0..2).chain(6..16).collect();
        let m = build_model(
            top,
            &[source("/r/b", 1, 2..6)],
            input(6),
            &HashMap::new(),
            &HashMap::new(),
        );
        let spec = &m.panels["/r/b"];
        assert_eq!(spec.side, BandSide::Below);
        assert_eq!((spec.row, spec.col), (0, 1));
        let (group, b) = m.panel_box("/r/b").unwrap();
        assert_eq!(group, 0);
        // Below the tiles, a band gap down; inside the grid's width.
        assert_eq!(b.top, 95.0 + BAND_GAP);
        assert!(b.x0 >= 0.0 && b.x0 + b.width <= m.metrics.width + 0.01);
        // The group grows by the band; the next row starts after it.
        assert!(m.offsets[1] >= b.top + b.height);
        assert_eq!(
            m.location[&3],
            EntryLocation::Panel {
                path: "/r/b".into(),
                group: 0,
                offset: 1
            }
        );
        assert_eq!(m.location[&7], EntryLocation::Grid { group: 0, col: 3 });
    }

    #[test]
    fn crowded_rows_put_the_second_panel_above_then_stacked() {
        let top: Vec<usize> = (0..4).collect();
        let sources = [
            source("/r/0", 0, 10..12),
            source("/r/1", 1, 12..14),
            source("/r/2", 2, 14..16),
        ];
        let m = build_model(top, &sources, input(4), &HashMap::new(), &HashMap::new());
        assert_eq!(m.panels["/r/0"].side, BandSide::Below);
        assert_eq!(m.panels["/r/1"].side, BandSide::Above);
        assert_eq!(m.panels["/r/2"].side, BandSide::Stacked);
        // Above the row: the tiles move down below it.
        let g = &m.geometry[0];
        let above = g.boxes.iter().find(|b| b.path == "/r/1").unwrap();
        assert!(g.row_top >= above.top + above.height);
        let stacked = g.boxes.iter().find(|b| b.path == "/r/2").unwrap();
        assert!(stacked.label.is_some());
        // A remembered side is kept: reopening never moves a panel.
        let remembered = HashMap::from([("/r/1".to_string(), BandSide::Below)]);
        let m = build_model(
            (0..4).collect(),
            &sources[1..],
            input(4),
            &remembered,
            &HashMap::new(),
        );
        assert_eq!(m.panels["/r/1"].side, BandSide::Below);
    }

    /// `clampPreferredHeight` and a grip drag (#1241, spec §9.2): the far
    /// edge follows the pointer, clamped between one row and the smaller
    /// of 70% of the viewport and the band's content; a panel above its
    /// row grows upward.
    #[test]
    fn a_grip_drag_sets_a_clamped_band_height_and_the_band_follows() {
        let bounds = (122.0, 560.0);
        assert_eq!(clamp_preferred_height(300.4, 1000.0, bounds), 300.0);
        assert_eq!(clamp_preferred_height(10.0, 1000.0, bounds), 122.0);
        assert_eq!(clamp_preferred_height(900.0, 1000.0, bounds), 560.0);
        assert_eq!(
            clamp_preferred_height(900.0, 400.0, bounds),
            400.0,
            "content caps"
        );
        assert_eq!(
            clamp_preferred_height(900.0, 50.0, bounds),
            122.0,
            "never below one row"
        );
        assert_eq!(clamp_preferred_height(f32::NAN, 400.0, bounds), 122.0);

        // 40 children in a 4-column grid: plenty of content to grow into.
        let top: Vec<usize> = (0..4).collect();
        let sources = [source("/r/0", 0, 10..50)];
        let m = build_model(
            top.clone(),
            &sources,
            input(4),
            &HashMap::new(),
            &HashMap::new(),
        );
        let range = m.grip_range("/r/0").unwrap();
        assert_eq!(range.side, BandSide::Below);
        assert_eq!(range.height, m.panel_box("/r/0").unwrap().1.height);
        assert_eq!(range.content, m.panels["/r/0"].content_height);
        let taller = range.drag(100.0, m.bounds);
        assert_eq!(taller, (range.height + 100.0).round());
        let preferred = HashMap::from([("/r/0".to_string(), taller)]);
        let m2 = build_model(top, &sources, input(4), &HashMap::new(), &preferred);
        assert_eq!(
            m2.panel_box("/r/0").unwrap().1.height,
            taller,
            "the band follows"
        );
        // Above the row, dragging up grows it.
        let above = GripRange {
            side: BandSide::Above,
            ..range
        };
        assert_eq!(above.drag(-50.0, m.bounds), (range.height + 50.0).round());
        assert!(m.grip_range("/r/none").is_none());
        assert_eq!(m.band_members("/r/0"), ["/r/0"]);
    }

    #[test]
    fn an_empty_or_failed_panel_keeps_one_content_row() {
        let mut s = source("/r/0", 0, 0..0);
        s.message = Some("Empty folder".into());
        let m = build_model(vec![0, 1], &[s], input(4), &HashMap::new(), &HashMap::new());
        assert_eq!(m.panels["/r/0"].content_rows, 1);
        assert_eq!(
            m.panel_box("/r/0").unwrap().1.height,
            m.row_height + PANEL_PAD_Y
        );
    }

    #[test]
    fn arrows_walk_the_panel_grid_then_leave_it_spatially() {
        let top: Vec<usize> = (0..2).chain(6..16).collect();
        let m = build_model(
            top,
            &[source("/r/b", 1, 2..6)],
            input(6),
            &HashMap::new(),
            &HashMap::new(),
        );
        let none = |_: &str| 0.0;
        let mv = |key, c| resolve_tile_move(&m, key, false, Some(c), &none);
        let cols = m.panels["/r/b"].cols;
        assert!(cols >= 2);
        // Down from the folder enters its panel; Right steps within it.
        let entered = mv(TileKey::Arrow(Arrow::Down), 1).unwrap();
        assert!((2..6).contains(&entered));
        assert_eq!(mv(TileKey::Arrow(Arrow::Right), 2), Some(3));
        // Up from the panel's first row returns to the grid row above.
        let up = mv(TileKey::Arrow(Arrow::Up), 2).unwrap();
        assert!([0, 1, 6, 7, 8, 9].contains(&up));
        // Down from the panel's last row reaches the next grid row.
        let down = mv(TileKey::Arrow(Arrow::Down), 5).unwrap();
        assert!((12..16).contains(&down));
        // Ctrl+Home/End: the first and last top-level tiles.
        assert_eq!(
            resolve_tile_move(&m, TileKey::Home, true, Some(4), &none),
            Some(0)
        );
        assert_eq!(
            resolve_tile_move(&m, TileKey::End, true, Some(4), &none),
            Some(15)
        );
        assert_eq!(
            resolve_tile_move(&m, TileKey::Home, false, Some(4), &none),
            None
        );
        // No cursor: the first tile.
        assert_eq!(
            resolve_tile_move(&m, TileKey::Arrow(Arrow::Down), false, None, &none),
            Some(0)
        );
    }

    #[test]
    fn panel_step_stops_at_edges_and_lands_on_a_short_last_row() {
        assert_eq!(panel_step(5, 3, 0, Arrow::Left), None);
        assert_eq!(panel_step(5, 3, 2, Arrow::Right), None);
        assert_eq!(panel_step(5, 3, 4, Arrow::Right), None);
        assert_eq!(panel_step(5, 3, 2, Arrow::Down), Some(4));
        assert_eq!(panel_step(5, 3, 1, Arrow::Up), None);
        assert_eq!(panel_step(5, 3, 4, Arrow::Down), None);
    }

    #[test]
    fn panel_more_and_reveal_follow_the_scroll() {
        let m = build_model(
            vec![0, 1],
            &[source("/r/0", 0, 10..60)],
            input(4),
            &HashMap::new(),
            &HashMap::new(),
        );
        assert!(m.panel_more_count("/r/0", 0.0) > 0);
        let max = m.panels["/r/0"].content_height - m.panel_box("/r/0").unwrap().1.height;
        assert_eq!(m.panel_more_count("/r/0", max), 0);
        let last_row = m.panels["/r/0"].content_rows - 1;
        let top = m.panel_reveal_top("/r/0", last_row, 0.0);
        assert!((top - max).abs() < 0.01);
        assert_eq!(m.panel_reveal_top("/r/0", 0, top), 0.0);
    }

    #[test]
    fn a_panel_fades_only_the_edges_with_tiles_scrolled_past() {
        assert_eq!(panel_fades(100.0, 200.0, 0.0), (false, false), "it fits");
        assert_eq!(panel_fades(500.0, 200.0, 0.0), (false, true));
        assert_eq!(panel_fades(500.0, 200.0, 150.0), (true, true));
        assert_eq!(panel_fades(500.0, 200.0, 300.0), (true, false));
        assert_eq!(panel_fades(500.0, 200.0, 9999.0), (true, false), "clamped");
        assert_eq!(panel_fades(500.0, 200.0, f32::NAN), (false, true));
    }
}
