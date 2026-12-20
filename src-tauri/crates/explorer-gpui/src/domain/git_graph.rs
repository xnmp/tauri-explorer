//! Commit-graph rules, ported from `src/lib/domain/git-graph.ts`,
//! `git-graph-view.ts`, `git-graph-branch-filter.ts` and the palette target
//! builder in `state/git-palette.ts`. Pure: no GPUI, no git.
//!
//! Layout follows the WebView's vertex/branch model (itself a reimplementation
//! of the VSCode Git Graph extension's documented behaviour):
//!
//! - A branch is an uninterrupted first-parent chain, one continuous line.
//! - Colours belong to branches, not lanes, and are reused once the branch
//!   holding one has ended above the row where the next branch starts.
//! - Merge edges snap to points already reserved for the same parent.
//! - The checked-out commit's first-parent line reserves lane 0.
//! - A line keeps its lane while the lane is free, so lines run parallel and
//!   cross over in a single row at their destination.

use std::collections::{HashMap, HashSet};

use crate::domain::format::compact_relative_time;
use crate::domain::panel_resize::ResizeSize;

/// One commit row as the graph shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphCommit {
    pub oid: String,
    pub short_oid: String,
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    /// Author time, Unix seconds.
    pub author_time: i64,
    pub summary: String,
    /// `stash@{N}` on rows woven in from the stash list.
    pub stash: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridPoint {
    pub lane: usize,
    pub row: usize,
}

/// One continuous line: an ordered run of grid points, one row apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchLine {
    pub color: usize,
    pub points: Vec<GridPoint>,
    /// A non-first-parent (merge) edge.
    pub merge_edge: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vertex {
    /// Column of the commit dot.
    pub lane: usize,
    /// Colour slot of the branch the commit sits on.
    pub color: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphLayout {
    pub vertices: Vec<Vertex>,
    pub branches: Vec<BranchLine>,
    pub lane_count: usize,
}

#[derive(Clone, PartialEq, Eq)]
enum Key {
    Head,
    Dot(usize),
    Line(usize),
}

struct VertexState {
    /// Rows of the parents (`None` when the parent is not loaded).
    parents: Vec<Option<usize>>,
    next_parent: usize,
    on_branch: Option<usize>,
    lane: Option<usize>,
    next_free_lane: usize,
    reserved: HashMap<usize, Key>,
}

struct Builder {
    vertices: Vec<VertexState>,
    head_rows: HashSet<usize>,
    branches: Vec<BranchLine>,
    color_ends: Vec<usize>,
    lane_count: usize,
    ids: usize,
}

impl Builder {
    fn available_color(&mut self, start_row: usize) -> usize {
        if let Some(i) = self.color_ends.iter().position(|&end| start_row > end) {
            return i;
        }
        self.color_ends.push(0);
        self.color_ends.len() - 1
    }

    fn set_color_end(&mut self, color: usize, row: usize) {
        self.color_ends[color] = row;
    }

    /// Reserved-or-fresh lane on `row` for `key`; prefers `preferred` when it
    /// is free so lines stay parallel.
    fn claim_point(&mut self, row: usize, key: Option<&Key>, preferred: Option<usize>) -> usize {
        let v = &mut self.vertices[row];
        if let Some(key) = key {
            if let Some((&lane, _)) = v.reserved.iter().find(|(_, k)| *k == key) {
                return lane;
            }
        }
        if let Some(p) = preferred {
            if !v.reserved.contains_key(&p) {
                return p;
            }
        }
        while v.reserved.contains_key(&v.next_free_lane) {
            v.next_free_lane += 1;
        }
        let lane = v.next_free_lane;
        self.lane_count = self.lane_count.max(lane + 1);
        lane
    }

    fn reserve(&mut self, row: usize, lane: usize, key: Key) {
        self.vertices[row].reserved.insert(lane, key);
        self.lane_count = self.lane_count.max(lane + 1);
    }

    fn place_dot(&mut self, row: usize) -> usize {
        if let Some(lane) = self.vertices[row].lane {
            return lane;
        }
        let on_head = self.head_rows.contains(&row);
        let lane = self.claim_point(row, on_head.then_some(&Key::Head), None);
        self.vertices[row].lane = Some(lane);
        if !on_head {
            self.reserve(row, lane, Key::Dot(row));
        }
        lane
    }

    fn determine_path(&mut self, start_row: usize, row_count: usize) {
        let parent_idx = self.vertices[start_row].next_parent;
        let parent_row = self.vertices[start_row]
            .parents
            .get(parent_idx)
            .copied()
            .flatten();
        let is_first_parent = parent_idx == 0;
        let mut follows_head = is_first_parent && self.head_rows.contains(&start_row);
        self.vertices[start_row].next_parent += 1;
        let start_lane = self.place_dot(start_row);

        let Some(parent_row) = parent_row else {
            if self.vertices[start_row].on_branch.is_none() {
                let color = self.available_color(start_row);
                self.vertices[start_row].on_branch = Some(color);
                self.set_color_end(color, start_row);
            }
            return;
        };

        // Merge edge, or a descent into an already-drawn branch.
        if !is_first_parent || self.vertices[parent_row].on_branch.is_some() {
            let joins = self.vertices[parent_row].on_branch;
            let color = if is_first_parent {
                // The edge is the tail of the CHILD's branch (#368).
                let color = match self.vertices[start_row].on_branch {
                    Some(c) => c,
                    None => self.available_color(start_row),
                };
                self.vertices[start_row].on_branch = Some(color);
                self.color_ends[color] = self.color_ends[color].max(parent_row);
                color
            } else {
                match joins {
                    Some(c) => c,
                    None => self.available_color(start_row),
                }
            };
            let id = Key::Line(self.ids);
            self.ids += 1;
            let mut line = BranchLine {
                color,
                points: vec![GridPoint {
                    lane: start_lane,
                    row: start_row,
                }],
                merge_edge: !is_first_parent,
            };
            let mut prev = start_lane;
            for row in start_row + 1..=parent_row {
                let lane = if row == parent_row {
                    if follows_head {
                        self.claim_point(row, Some(&Key::Head), None)
                    } else {
                        self.place_dot(row)
                    }
                } else if follows_head {
                    self.claim_point(row, Some(&Key::Head), None)
                } else {
                    let lane = self.claim_point(row, Some(&id), Some(prev));
                    self.reserve(row, lane, id.clone());
                    lane
                };
                line.points.push(GridPoint { lane, row });
                prev = lane;
            }
            if joins.is_none() {
                self.vertices[parent_row].on_branch = Some(color);
                self.set_color_end(color, parent_row);
            }
            self.branches.push(line);
            return;
        }

        // Fresh descent: this vertex starts a first-parent chain.
        let color = match self.vertices[start_row].on_branch {
            Some(c) => c,
            None => self.available_color(start_row),
        };
        self.vertices[start_row].on_branch = Some(color);
        let id = Key::Line(self.ids);
        self.ids += 1;
        let mut line = BranchLine {
            color,
            points: vec![GridPoint {
                lane: start_lane,
                row: start_row,
            }],
            merge_edge: false,
        };
        let mut target = parent_row;
        let mut prev = start_lane;
        for row in start_row + 1..row_count {
            let is_target = row == target;
            let lane = if is_target {
                if follows_head {
                    self.claim_point(row, Some(&Key::Head), None)
                } else {
                    self.place_dot(row)
                }
            } else if follows_head {
                self.claim_point(row, Some(&Key::Head), None)
            } else {
                let lane = self.claim_point(row, Some(&id), Some(prev));
                self.reserve(row, lane, id.clone());
                lane
            };
            line.points.push(GridPoint { lane, row });
            prev = lane;
            if !is_target {
                continue;
            }
            if self.head_rows.contains(&row) {
                follows_head = true;
            }
            if self.vertices[row].on_branch.is_some() {
                break; // joined an existing line
            }
            self.vertices[row].on_branch = Some(color);
            self.vertices[row].next_parent = self.vertices[row].next_parent.max(1);
            match self.vertices[row].parents.first().copied().flatten() {
                Some(next) => target = next,
                None => break,
            }
        }
        let last = line.points.last().map_or(start_row, |p| p.row);
        self.set_color_end(color, last);
        self.branches.push(line);
    }
}

/// `assignLayout`: lanes, colours and continuous lines for `commits` (newest
/// first). `head_oid` pins the checked-out commit's first-parent line to
/// lane 0.
pub fn assign_layout(commits: &[GraphCommit], head_oid: Option<&str>) -> GraphLayout {
    let index: HashMap<&str, usize> = commits
        .iter()
        .enumerate()
        .map(|(i, c)| (c.oid.as_str(), i))
        .collect();
    let vertices: Vec<VertexState> = commits
        .iter()
        .map(|c| VertexState {
            parents: c
                .parents
                .iter()
                .map(|p| index.get(p.as_str()).copied())
                .collect(),
            next_parent: 0,
            on_branch: None,
            lane: None,
            next_free_lane: 0,
            reserved: HashMap::new(),
        })
        .collect();
    let mut head_rows = HashSet::new();
    let mut head_row = head_oid.and_then(|h| index.get(h).copied());
    while let Some(row) = head_row {
        if !head_rows.insert(row) {
            break;
        }
        head_row = vertices[row].parents.first().copied().flatten();
    }
    let mut b = Builder {
        vertices,
        head_rows,
        branches: Vec::new(),
        color_ends: Vec::new(),
        lane_count: 1,
        ids: 0,
    };
    if !b.head_rows.is_empty() {
        for v in &mut b.vertices {
            v.reserved.insert(0, Key::Head);
        }
    }
    let n = commits.len();
    let mut i = 0;
    while i < n {
        let v = &b.vertices[i];
        if v.next_parent < v.parents.len() {
            b.determine_path(i, n);
        } else if v.on_branch.is_none() {
            b.place_dot(i);
            let color = b.available_color(i);
            b.vertices[i].on_branch = Some(color);
            b.set_color_end(color, i);
        } else {
            i += 1;
        }
    }
    GraphLayout {
        vertices: b
            .vertices
            .iter()
            .map(|v| Vertex {
                lane: v.lane.unwrap_or(0),
                color: v.on_branch.unwrap_or(0),
            })
            .collect(),
        branches: b.branches,
        lane_count: b.lane_count,
    }
}

/// A line piece crossing one row: from `from_lane` at the row above (or this
/// row's centre) to `to_lane` at this row's centre (or the row below).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub from_lane: usize,
    pub to_lane: usize,
    pub color: usize,
    /// True for the first segment of a non-first-parent merge edge (#390):
    /// when stretched by an inline row expansion, it crosses out of the child
    /// dot immediately so its vertical stretch runs in its destination lane
    /// instead of covering the trunk below the child dot.
    pub merge_edge_first: bool,
    /// A piece of the Uncommitted Changes row's connector to HEAD
    /// (`splitUncommittedLine`'s `dirty` part): drawn grey and dashed
    /// instead of in its line's colour (`GitGraphLanes.svelte`).
    pub dirty: bool,
}

/// `GitGraphLanes.svelte`'s uncommitted connector: `stroke="#808080"`.
pub const UNCOMMITTED_STROKE: u32 = 0x808080;
/// Its `stroke-dasharray="4 3"`, in design pixels.
pub const UNCOMMITTED_DASH: [f32; 2] = [4.0, 3.0];

/// How a lane segment strokes: colour, opacity and dashes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentStyle {
    pub rgb: u32,
    pub alpha: f32,
    pub dashed: bool,
}

/// `GitGraphLanes.svelte`'s strokes: a line's palette colour, or the
/// uncommitted connector's grey `4 3` dashes (GG3-7); dimmed to 0.16
/// while a trace is active and does not light it (`lit == Some(false)`).
/// A lit connector takes its line's colour, since the WebView's trace
/// overlay paints the lineage over it.
pub fn segment_style(seg: &Segment, lit: Option<bool>) -> SegmentStyle {
    let dashed = seg.dirty && lit != Some(true);
    SegmentStyle {
        rgb: if dashed {
            UNCOMMITTED_STROKE
        } else {
            palette_color(seg.color)
        },
        alpha: if lit == Some(false) { 0.16 } else { 1.0 },
        dashed,
    }
}

/// `splitUncommittedLine` over the line leaving the synthetic row (row 0,
/// `uncommittedBranch`): its index in `layout.branches` and how many of
/// its segments, from the top, belong to the dirty connector, which runs
/// down to HEAD's row (at least one segment, as in the WebView, when HEAD
/// is not on the line or not loaded). `None` without an Uncommitted
/// Changes row.
pub fn uncommitted_connector(
    layout: &GraphLayout,
    commits: &[GraphCommit],
    head_oid: Option<&str>,
) -> Option<(usize, usize)> {
    if commits.first()?.oid != UNCOMMITTED_OID {
        return None;
    }
    let line = layout
        .branches
        .iter()
        .position(|b| b.points.first().is_some_and(|p| p.row == 0))?;
    let head_row = head_oid.and_then(|h| commits.iter().position(|c| c.oid == h));
    let split = head_row
        .and_then(|row| {
            layout.branches[line]
                .points
                .iter()
                .position(|p| p.row == row)
        })
        .unwrap_or(0)
        .max(1);
    Some((line, split))
}

/// What fills a commit mark ([`VertexMark`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkFill {
    /// The line's palette colour.
    Line,
    /// `var(--background-card)`.
    Card,
    None,
}

/// One disc of a commit's mark in `GitGraphLanes.svelte`, in design px:
/// the SVG circle's outer edge (`r` plus half its centred stroke), its
/// ring width (the stroke) and colours. `stroke: None` is the line colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexMark {
    pub radius: f32,
    pub ring: f32,
    pub fill: MarkFill,
    pub stroke: Option<u32>,
}

/// `GitGraphLanes.svelte`'s vertex circles: a filled r=4 dot; the
/// Uncommitted Changes row's open circle (r=4, card fill, 2px `#808080`
/// stroke, GG3-7); a stash's ring (r=4.5, 2px stroke, no fill) around an
/// r=2 dot (GG3-9). Painted in order.
pub fn vertex_marks(synthetic: bool, stash: bool) -> Vec<VertexMark> {
    if synthetic {
        vec![VertexMark {
            radius: 5.0,
            ring: 2.0,
            fill: MarkFill::Card,
            stroke: Some(UNCOMMITTED_STROKE),
        }]
    } else if stash {
        vec![
            VertexMark {
                radius: 5.5,
                ring: 2.0,
                fill: MarkFill::None,
                stroke: None,
            },
            VertexMark {
                radius: 2.0,
                ring: 0.0,
                fill: MarkFill::Line,
                stroke: None,
            },
        ]
    } else {
        vec![VertexMark {
            radius: 4.0,
            ring: 0.0,
            fill: MarkFill::Line,
            stroke: None,
        }]
    }
}

/// What one virtualized row draws: the line halves entering it from above and
/// leaving it downwards. Lines advance exactly one row per point, so every
/// line is the union of these halves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowGeometry {
    pub from_above: Vec<Segment>,
    pub to_below: Vec<Segment>,
}

/// Per-row geometry for `layout` over `rows` rows. `connector` is
/// [`uncommitted_connector`]'s answer: those segments come out `dirty`.
pub fn row_geometry(
    layout: &GraphLayout,
    rows: usize,
    connector: Option<(usize, usize)>,
) -> Vec<RowGeometry> {
    let mut out = vec![RowGeometry::default(); rows];
    for (line_ix, line) in layout.branches.iter().enumerate() {
        for (seg_ix, pair) in line.points.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let seg = Segment {
                from_lane: a.lane,
                to_lane: b.lane,
                color: line.color,
                merge_edge_first: line.merge_edge && seg_ix == 0,
                dirty: connector.is_some_and(|(l, split)| l == line_ix && seg_ix < split),
            };
            if let Some(g) = out.get_mut(a.row) {
                g.to_below.push(seg);
            }
            if let Some(g) = out.get_mut(b.row) {
                g.from_above.push(seg);
            }
        }
    }
    out
}

/// How a single segment between `row` (centred at `row_height / 2`) and
/// `row + 1` (centred at `row_height + extra + row_height / 2`) routes across
/// an inline expansion of height `extra` (#221, #390).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StretchedEdge {
    /// Same lane at both ends: one vertical line.
    Vertical { lane: usize },
    /// No expansion (`extra <= 0.5`): ordinary single-row cubic crossing.
    Normal { from_lane: usize, to_lane: usize },
    /// First segment of a merge edge stretched by an expansion (#390): crosses
    /// out of the child dot within the first `row_height` (`cross_start_y` ->
    /// `cross_end_y`), then runs vertically in `to_lane` to `end_y`.
    CrossImmediately {
        from_lane: usize,
        to_lane: usize,
        cross_start_y: f32,
        cross_end_y: f32,
        end_y: f32,
    },
    /// Any other stretched segment (#221): stays vertical in `from_lane` down
    /// to `cross_start_y` (`end_y - row_height`), then crosses into `to_lane`
    /// in the final `row_height`.
    CrossAtDestination {
        from_lane: usize,
        to_lane: usize,
        start_y: f32,
        cross_start_y: f32,
        end_y: f32,
    },
}

/// Row `ix`'s height in device px for rows of `design` px at zoom `scale`:
/// the gap between the rounded edges `ix` and `ix + 1`, as WebKit snaps a
/// fractional pitch (28px at 140% is 39.2, so 39 and 40 px rows whose tops
/// sit at the rounded multiples of 39.2). Rounding each row's own height
/// drifted a pixel every five rows.
pub fn pitched_row_height(ix: usize, design: f32, scale: f32) -> f32 {
    let edge = |k: usize| (k as f64 * f64::from(design) * f64::from(scale)).round();
    (edge(ix + 1) - edge(ix)) as f32
}

/// Geometry of a segment leaving a row across an inline expansion of height
/// `extra` (`branchPath` in `src/lib/domain/git-graph.ts`, #221, #390).
pub fn stretched_edge(seg: Segment, row_height: f32, extra: f32) -> StretchedEdge {
    if seg.from_lane == seg.to_lane {
        return StretchedEdge::Vertical {
            lane: seg.from_lane,
        };
    }
    if extra <= 0.5 {
        return StretchedEdge::Normal {
            from_lane: seg.from_lane,
            to_lane: seg.to_lane,
        };
    }
    let y1 = row_height * 0.5;
    let y2 = row_height + extra + row_height * 0.5;
    if seg.merge_edge_first && y2 - row_height > y1 + 0.5 {
        StretchedEdge::CrossImmediately {
            from_lane: seg.from_lane,
            to_lane: seg.to_lane,
            cross_start_y: y1,
            cross_end_y: y1 + row_height,
            end_y: y2,
        }
    } else {
        StretchedEdge::CrossAtDestination {
            from_lane: seg.from_lane,
            to_lane: seg.to_lane,
            start_y: y1,
            cross_start_y: (y2 - row_height).max(y1),
            end_y: y2,
        }
    }
}

/// First-parent lineage trace (`traceGraphLineage`, RM-6): which rows and
/// drawn segments belong to the hovered/selected commit's branch line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineageTrace {
    pub rows: HashSet<usize>,
    pub segments: Vec<BranchLine>,
    /// `(top_row, from_lane, to_lane, color)` for every 1-row piece in
    /// `segments`, so the renderer classifies each painted edge in O(1).
    pub lit_edges: HashSet<(usize, usize, usize, usize)>,
}

/// `traceGraphLineage`: walks older commits via `parents[0]` and newer
/// commits via the nearest first-parent child that shares a drawn non-merge
/// branch line (never guessing by lane number or recycled colour), plus any
/// merge-edge absorption arc ending on a traced row.
pub fn trace_branch_lineage(
    commits: &[GraphCommit],
    layout: &GraphLayout,
    from_row: usize,
) -> LineageTrace {
    if from_row >= commits.len()
        || from_row >= layout.vertices.len()
        || commits[from_row].oid.is_empty()
    {
        return LineageTrace::default();
    }

    let vertex_key =
        |row: usize| -> Option<(usize, usize)> { layout.vertices.get(row).map(|v| (row, v.lane)) };

    let mut ordinary_lines_by_point: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    let mut branch_point_indices: Vec<HashMap<(usize, usize), usize>> =
        Vec::with_capacity(layout.branches.len());
    for (line_idx, line) in layout.branches.iter().enumerate() {
        let mut indices = HashMap::with_capacity(line.points.len());
        for (pt_idx, pt) in line.points.iter().enumerate() {
            let key = (pt.row, pt.lane);
            indices.insert(key, pt_idx);
            if !line.merge_edge {
                ordinary_lines_by_point
                    .entry(key)
                    .or_default()
                    .push(line_idx);
            }
        }
        branch_point_indices.push(indices);
    }

    let mut row_by_oid: HashMap<&str, usize> = HashMap::with_capacity(commits.len());
    let mut first_parent_children: HashMap<&str, Vec<usize>> = HashMap::new();
    for (row, commit) in commits.iter().enumerate() {
        if commit.stash.is_none() && !commit.oid.is_empty() {
            row_by_oid.insert(commit.oid.as_str(), row);
        }
        if !commit.oid.is_empty() {
            if let Some(parent_oid) = commit.parents.first() {
                first_parent_children
                    .entry(parent_oid.as_str())
                    .or_default()
                    .push(row);
            }
        }
    }

    let shares_branch_edge = |child_row: usize, parent_row: usize| -> bool {
        let (Some(child_key), Some(parent_key)) = (vertex_key(child_row), vertex_key(parent_row))
        else {
            return false;
        };
        let Some(parent_lines) = ordinary_lines_by_point.get(&parent_key) else {
            return false;
        };
        let parent_set: HashSet<usize> = parent_lines.iter().copied().collect();
        ordinary_lines_by_point
            .get(&child_key)
            .is_some_and(|lines| {
                lines.iter().any(|&line_idx| {
                    parent_set.contains(&line_idx)
                        && branch_point_indices[line_idx]
                            .get(&child_key)
                            .zip(branch_point_indices[line_idx].get(&parent_key))
                            .is_some_and(|(a, b)| a < b)
                })
            })
    };

    let mut rows = HashSet::new();
    rows.insert(from_row);

    // Older ancestry via first parent strictly below current row.
    let mut current_row = from_row;
    while let Some(parent_oid) = commits[current_row].parents.first() {
        let Some(&parent_row) = row_by_oid.get(parent_oid.as_str()) else {
            break;
        };
        if parent_row <= current_row || !rows.insert(parent_row) {
            break;
        }
        current_row = parent_row;
    }

    // Newer ancestry via nearest non-stash first-parent child on the same drawn line.
    current_row = from_row;
    loop {
        let oid = commits[current_row].oid.as_str();
        if oid.is_empty() || current_row >= layout.vertices.len() {
            break;
        }
        let mut child_row = None;
        if let Some(children) = first_parent_children.get(oid) {
            for &row in children.iter().rev() {
                if row < current_row
                    && commits[row].stash.is_none()
                    && shares_branch_edge(row, current_row)
                {
                    child_row = Some(row);
                    break;
                }
            }
        }
        let Some(next) = child_row else {
            break;
        };
        if !rows.insert(next) {
            break;
        }
        current_row = next;
    }

    let mut intervals_by_line: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    for &child_row in &rows {
        let Some(parent_oid) = commits[child_row].parents.first() else {
            continue;
        };
        let Some(&parent_row) = row_by_oid.get(parent_oid.as_str()) else {
            continue;
        };
        if parent_row <= child_row || !rows.contains(&parent_row) {
            continue;
        }
        let (Some(child_key), Some(parent_key)) = (vertex_key(child_row), vertex_key(parent_row))
        else {
            continue;
        };
        let Some(parent_lines) = ordinary_lines_by_point.get(&parent_key) else {
            continue;
        };
        let parent_set: HashSet<usize> = parent_lines.iter().copied().collect();
        if let Some(child_lines) = ordinary_lines_by_point.get(&child_key) {
            for &line_idx in child_lines {
                if !parent_set.contains(&line_idx) {
                    continue;
                }
                let indices = &branch_point_indices[line_idx];
                if let (Some(&start), Some(&end)) =
                    (indices.get(&child_key), indices.get(&parent_key))
                {
                    if start < end {
                        intervals_by_line
                            .entry(line_idx)
                            .or_default()
                            .push((start, end));
                    }
                }
            }
        }
    }

    let mut segments = Vec::new();
    let mut lit_edges = HashSet::new();
    for (line_idx, line) in layout.branches.iter().enumerate() {
        if line.merge_edge {
            if line.points.last().is_some_and(|p| rows.contains(&p.row)) {
                for pair in line.points.windows(2) {
                    lit_edges.insert((pair[0].row, pair[0].lane, pair[1].lane, line.color));
                }
                segments.push(line.clone());
            }
            continue;
        }
        let Some(mut intervals) = intervals_by_line.remove(&line_idx) else {
            continue;
        };
        intervals.sort_by_key(|&(s, _)| s);
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (start, end) in intervals {
            if let Some(prev) = merged.last_mut().filter(|prev| start <= prev.1) {
                prev.1 = prev.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        for (start, end) in merged {
            let pts = line.points[start..=end].to_vec();
            for pair in pts.windows(2) {
                lit_edges.insert((pair[0].row, pair[0].lane, pair[1].lane, line.color));
            }
            segments.push(BranchLine {
                color: line.color,
                points: pts,
                merge_edge: false,
            });
        }
    }

    LineageTrace {
        rows,
        segments,
        lit_edges,
    }
}

/// Reference-default 12-colour palette (RGB).
pub const GRAPH_PALETTE: [u32; 12] = [
    0x0085d9, 0xd9008f, 0x00d90a, 0xd98500, 0xa300d9, 0xff0000, 0x00d9cc, 0xe138e8, 0x85d900,
    0xdc5b23, 0x6f24d6, 0xffcc00,
];

/// `AVATAR_COLORS` (`domain/git-avatar.ts`).
pub const AVATAR_COLORS: [u32; 12] = [
    0x2563eb, 0x7c3aed, 0xc026d3, 0xdb2777, 0xdc2626, 0xea580c, 0xca8a04, 0x16a34a, 0x0891b2,
    0x4f46e5, 0x9333ea, 0x0d9488,
];

/// An author's local avatar: an initial on a colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvatarFallback {
    pub initial: String,
    pub color: u32,
}

/// `avatarFallback` (`domain/git-avatar.ts`, GG3-8): the deterministic
/// local avatar the WebView draws before and after any image lookup. The
/// colour is FNV-1a over the UTF-16 units of `lowercase(trimmed name) NUL
/// lowercase(trimmed email)`; the initial is the first character of the
/// trimmed name (else the email) uppercased, or `?`. A name starting
/// outside the BMP keeps its whole character where JavaScript's `charAt`
/// would take a lone surrogate.
pub fn avatar_fallback(name: &str, email: &str) -> AvatarFallback {
    let name = name.trim();
    let email = email.trim().to_lowercase();
    let identity = format!("{}\0{}", name.to_lowercase(), email);
    let mut hash: u32 = 2_166_136_261;
    for unit in identity.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(16_777_619);
    }
    let source = if name.is_empty() {
        email.as_str()
    } else {
        name
    };
    let initial = source
        .chars()
        .next()
        .map_or_else(|| "?".to_string(), |c| c.to_uppercase().collect());
    AvatarFallback {
        initial,
        color: AVATAR_COLORS[hash as usize % AVATAR_COLORS.len()],
    }
}

pub fn palette_color(slot: usize) -> u32 {
    GRAPH_PALETTE[slot % GRAPH_PALETTE.len()]
}

// ── Branch-line stepping (#530) ─────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineDirection {
    Older,
    Newer,
}

/// `stepOnBranchLine`: the row of the neighbouring commit along `from`'s
/// first-parent line, skipping rows of other lines. Stash rows are never a
/// target; `Older` only looks down and `Newer` only up.
pub fn step_on_branch_line(
    commits: &[GraphCommit],
    from: usize,
    direction: LineDirection,
) -> Option<usize> {
    let row = commits.get(from)?;
    match direction {
        LineDirection::Older => {
            let parent = row.parents.first()?;
            (from + 1..commits.len())
                .find(|&r| commits[r].stash.is_none() && &commits[r].oid == parent)
        }
        LineDirection::Newer => (0..from)
            .rev()
            .find(|&r| commits[r].stash.is_none() && commits[r].parents.first() == Some(&row.oid)),
    }
}

// ── Ref chips ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch,
    Tag,
    Head,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefDecoration {
    pub kind: RefKind,
    pub name: String,
}

/// A remote branch no local branch groups: keeps its remote/branch split so
/// the menu can offer a tracking checkout (#432).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteChip {
    pub name: String,
    pub remote: String,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadChip {
    pub name: String,
    /// Remotes tracking a branch of the same name.
    pub remotes: Vec<String>,
    /// The checked-out branch.
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefChips {
    pub is_head: bool,
    pub heads: Vec<HeadChip>,
    pub remotes: Vec<RemoteChip>,
    pub tags: Vec<String>,
}

/// Splits `origin/feat/x` at the first slash.
pub fn split_remote_ref(name: &str) -> RemoteChip {
    match name.find('/') {
        Some(i) if i > 0 => RemoteChip {
            name: name.to_string(),
            remote: name[..i].to_string(),
            branch: name[i + 1..].to_string(),
        },
        _ => RemoteChip {
            name: name.to_string(),
            remote: name.to_string(),
            branch: name.to_string(),
        },
    }
}

/// `groupRefChips`: local branches nest the remotes tracking them, the
/// checked-out branch (only that one, #433) is active and sorts first.
pub fn group_ref_chips(decorations: &[RefDecoration], head_branch: Option<&str>) -> RefChips {
    let is_head = decorations.iter().any(|r| r.kind == RefKind::Head);
    let remote_names: Vec<&str> = decorations
        .iter()
        .filter(|r| r.kind == RefKind::RemoteBranch)
        .map(|r| r.name.as_str())
        .collect();
    let mut used = HashSet::new();
    let mut heads: Vec<HeadChip> = decorations
        .iter()
        .filter(|r| r.kind == RefKind::LocalBranch)
        .map(|r| {
            let remotes = remote_names
                .iter()
                .filter(|rn| split_remote_ref(rn).branch == r.name && rn.contains('/'))
                .map(|rn| {
                    used.insert(*rn);
                    split_remote_ref(rn).remote
                })
                .collect();
            HeadChip {
                name: r.name.clone(),
                remotes,
                active: is_head && head_branch == Some(r.name.as_str()),
            }
        })
        .collect();
    heads.sort_by_key(|h| !h.active);
    RefChips {
        is_head,
        heads,
        remotes: remote_names
            .iter()
            .filter(|rn| !used.contains(*rn))
            .map(|rn| split_remote_ref(rn))
            .collect(),
        tags: decorations
            .iter()
            .filter(|r| r.kind == RefKind::Tag)
            .map(|r| r.name.clone())
            .collect(),
    }
}

/// `detachedHeadIndicator` (#524): the standing badge text and tooltip, or
/// `None` while HEAD is on a branch (an unborn branch is not detached).
pub fn detached_head_indicator(detached: bool, head_oid: Option<&str>) -> Option<(String, String)> {
    if !detached {
        return None;
    }
    let short: String = head_oid.unwrap_or("").trim().chars().take(7).collect();
    let at = if short.is_empty() {
        String::new()
    } else {
        format!(" at {short}")
    };
    let label = if short.is_empty() {
        "DETACHED HEAD".to_string()
    } else {
        format!("DETACHED HEAD @ {short}")
    };
    Some((
        label,
        format!(
            "HEAD is detached{at} \u{2014} new commits belong to no branch and can be lost. Check out a branch to reattach."
        ),
    ))
}

// ── Branch filter (#342, #411–#413, #515) ───────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchEntry {
    /// Shorthand: `main` or `origin/main`.
    pub name: String,
    pub remote: bool,
}

/// Remote-tracking branches with no local branch of the same shorthand.
pub fn remote_only_branch_names(branches: &[BranchEntry]) -> Vec<String> {
    let locals: HashSet<&str> = branches
        .iter()
        .filter(|b| !b.remote)
        .map(|b| b.name.as_str())
        .collect();
    let mut seen = HashSet::new();
    branches
        .iter()
        .filter(|b| b.remote && !locals.contains(split_remote_ref(&b.name).branch.as_str()))
        .filter(|b| seen.insert(b.name.clone()))
        .map(|b| b.name.clone())
        .collect()
}

/// A `git_log` walk's seeds: explicit tips (`None` = HEAD + every branch) and
/// tips subtracted from whichever seed set is used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchQuery {
    pub branches: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
}

/// `branchWalkQuery`: "hide remote-only" is a subtraction, never folded into
/// the explicit list, so HEAD stays seeded and local-only still applies.
pub fn branch_walk_query(
    branches: &[BranchEntry],
    selected: Option<&[String]>,
    hide_remote_only: bool,
) -> BranchQuery {
    let hidden = if hide_remote_only {
        remote_only_branch_names(branches)
    } else {
        Vec::new()
    };
    BranchQuery {
        branches: selected.map(<[String]>::to_vec),
        exclude: (!hidden.is_empty()).then_some(hidden),
    }
}

/// Checkbox semantics: from "all", unchecking X shows everything but X; a
/// selection equal to the whole list collapses back to "all" (`None`).
pub fn toggle_branch_in_filter(
    filter: Option<&[String]>,
    all: &[String],
    name: &str,
) -> Option<Vec<String>> {
    let current: Vec<String> = filter.unwrap_or(all).to_vec();
    let next: Vec<String> = if current.iter().any(|n| n == name) {
        current.into_iter().filter(|n| n != name).collect()
    } else {
        let mut v = current;
        v.push(name.to_string());
        v
    };
    (next.len() != all.len()).then_some(next)
}

/// Select/deselect all (#413): everything shown → none; otherwise → all.
pub fn toggle_all_branches(filter: Option<&[String]>) -> Option<Vec<String>> {
    match filter {
        None => Some(Vec::new()),
        Some(_) => None,
    }
}

/// Whether `name` is walked. A branch hidden as remote-only never is.
pub fn is_branch_shown(name: &str, filter: Option<&[String]>, hidden_remote_only: bool) -> bool {
    !hidden_remote_only && filter.is_none_or(|f| f.iter().any(|n| n == name))
}

/// Case-insensitive substring search over the branch list.
pub fn filter_branches_by_query<'a>(
    branches: &'a [BranchEntry],
    query: &str,
) -> Vec<&'a BranchEntry> {
    let needle = query.to_lowercase();
    branches
        .iter()
        .filter(|b| b.name.to_lowercase().contains(&needle))
        .collect()
}

/// Exact ref identity for fork-point lookup (`branchRef`, R:gg-02):
/// `refs/remotes/<name>` for remote branches, `refs/heads/<name>` for local.
pub fn branch_ref(branch: &BranchEntry) -> String {
    if branch.remote {
        format!("refs/remotes/{}", branch.name)
    } else {
        format!("refs/heads/{}", branch.name)
    }
}

/// Distinct, sorted, non-empty branch-creator names (`authorOptions`, #376).
pub fn author_options(authors: &HashMap<String, String>) -> Vec<String> {
    let mut names: Vec<String> = authors
        .values()
        .filter(|a| !a.is_empty())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    names.sort();
    names
}

/// Branches an author checkbox governs (`branchesByAuthor`, #412, #515).
/// Branches hidden by "Hide remote-only branches" are excluded.
pub fn branches_by_author(
    branches: &[BranchEntry],
    authors: &HashMap<String, String>,
    author: &str,
    hidden_remote_only: &HashSet<String>,
) -> Vec<String> {
    branches
        .iter()
        .filter(|b| {
            authors.get(&b.name).map(String::as_str) == Some(author)
                && !hidden_remote_only.contains(&b.name)
        })
        .map(|b| b.name.clone())
        .collect()
}

/// Whether every branch an author governs is currently shown (`isAuthorShown`).
pub fn is_author_shown(
    author_branches: &[String],
    filter: Option<&[String]>,
    hidden_remote_only: &HashSet<String>,
) -> bool {
    !author_branches.is_empty()
        && author_branches
            .iter()
            .all(|name| is_branch_shown(name, filter, hidden_remote_only.contains(name)))
}

/// Ticking an author selects all their branches; unticking deselects them
/// (`toggleAuthorInFilter`, #412).
pub fn toggle_author_in_filter(
    filter: Option<&[String]>,
    all: &[String],
    author_branches: &[String],
) -> Option<Vec<String>> {
    let mut current: HashSet<String> = filter.unwrap_or(all).iter().cloned().collect();
    let all_selected =
        !author_branches.is_empty() && author_branches.iter().all(|n| current.contains(n));
    for name in author_branches {
        if all_selected {
            current.remove(name);
        } else {
            current.insert(name.clone());
        }
    }
    if current.len() == all.len() {
        None
    } else {
        let mut out: Vec<String> = all
            .iter()
            .filter(|n| current.contains(*n))
            .cloned()
            .collect();
        for n in current {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        Some(out)
    }
}

// ── Branch status badges (#1081) ────────────────────────────────────────────

/// Trunk-aware branch classification (`domain/git-branch-status.ts`, #1081),
/// reused directly from `explorer_platform::git_branch_status`.
pub use explorer_platform::git_branch_status::BranchStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchStatusBadge {
    pub status: BranchStatus,
    pub label: &'static str,
    pub title: String,
}

/// Informational badge for a classified branch; `Unknown` shows none (#1081).
/// Never affects row muting.
pub fn branch_status_badge(
    status: Option<BranchStatus>,
    trunk: Option<&str>,
) -> Option<BranchStatusBadge> {
    let into = trunk.unwrap_or("trunk");
    match status? {
        BranchStatus::Merged => Some(BranchStatusBadge {
            status: BranchStatus::Merged,
            label: "merged",
            title: format!("Merged into {into}"),
        }),
        BranchStatus::SquashMerged => Some(BranchStatusBadge {
            status: BranchStatus::SquashMerged,
            label: "squashed",
            title: format!("Squash-merged into {into}"),
        }),
        BranchStatus::Stale => Some(BranchStatusBadge {
            status: BranchStatus::Stale,
            label: "stale",
            title: "Behind its tracking counterpart \u{2014} not merged; pull or push to update it"
                .into(),
        }),
        BranchStatus::Unknown => None,
    }
}

// ── Base-update merge muting (#527) ─────────────────────────────────────────

/// Open-PR metadata needed to distinguish a base-branch sync merge from an
/// unrelated merge into a PR branch (`OpenPrBaseLike`, #527).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPrBase {
    pub number: u64,
    pub head_ref: String,
    pub base_ref: String,
    pub base_remote: Option<String>,
}

/// `baseUpdateMergeOids` (#527): OIDs on open PR first-parent chains whose
/// non-first parent is reachable from the PR's configured base ref. Prefers
/// `<base_remote>/<base_ref>` over a stale local base ref.
pub fn base_update_merge_oids(
    commits: &[GraphCommit],
    decorations: &HashMap<String, Vec<RefDecoration>>,
    prs: &[OpenPrBase],
) -> HashSet<String> {
    if prs.is_empty() {
        return HashSet::new();
    }
    let commits_by_oid: HashMap<&str, &GraphCommit> =
        commits.iter().map(|c| (c.oid.as_str(), c)).collect();
    let branch_tip = |branch: &str, preferred_remote: Option<&str>| -> Option<&str> {
        let mut local_tip: Option<&str> = None;
        let mut remote_tip: Option<&str> = None;
        let preferred_name = preferred_remote.map(|r| format!("{r}/{branch}"));
        for (oid, refs) in decorations {
            for r in refs {
                if r.kind == RefKind::LocalBranch && r.name == branch {
                    local_tip = Some(oid.as_str());
                }
                if r.kind == RefKind::RemoteBranch {
                    if preferred_name.as_deref() == Some(r.name.as_str()) {
                        return Some(oid.as_str());
                    }
                    let suffix = r
                        .name
                        .split_once('/')
                        .map_or(r.name.as_str(), |(_, rest)| rest);
                    if suffix == branch {
                        remote_tip = Some(oid.as_str());
                    }
                }
            }
        }
        local_tip.or(remote_tip)
    };
    let reachable_from = |tip: &str| -> HashSet<String> {
        let mut reachable = HashSet::new();
        let mut pending = vec![tip];
        while let Some(oid) = pending.pop() {
            if !reachable.insert(oid.to_string()) {
                continue;
            }
            if let Some(commit) = commits_by_oid.get(oid) {
                for parent in &commit.parents {
                    pending.push(parent.as_str());
                }
            }
        }
        reachable
    };

    let mut base_updates = HashSet::new();
    for pr in prs {
        let Some(head_tip) = branch_tip(&pr.head_ref, None) else {
            continue;
        };
        let Some(base_tip) = branch_tip(&pr.base_ref, pr.base_remote.as_deref()) else {
            continue;
        };
        let base_history = reachable_from(base_tip);
        let mut visited = HashSet::new();
        let mut current = Some(head_tip);
        while let Some(oid) = current {
            if !visited.insert(oid) {
                break;
            }
            let Some(commit) = commits_by_oid.get(oid) else {
                break;
            };
            if commit
                .parents
                .iter()
                .skip(1)
                .any(|parent| base_history.contains(parent.as_str()))
            {
                base_updates.insert(oid.to_string());
            }
            current = commit.parents.first().map(String::as_str);
        }
    }
    base_updates
}

/// Whether the independently persisted base-update preference applies (#527).
pub fn should_mute_base_update_merge(
    oid: &str,
    base_updates: &HashSet<String>,
    enabled: bool,
) -> bool {
    enabled && base_updates.contains(oid)
}

/// Visual trace classification for a commit row while lineage tracing is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowTraceState {
    Lit,
    Dim,
}

impl RowTraceState {
    pub fn as_str(self) -> &'static str {
        match self {
            RowTraceState::Lit => "lit",
            RowTraceState::Dim => "dim",
        }
    }

    pub fn is_dim(self) -> bool {
        self == RowTraceState::Dim
    }
}

/// Single source of truth for whether `row_ix` is lit or dimmed by `trace`
/// (shared by the row renderer and headless test probes).
pub fn row_trace_state(row_ix: usize, trace: Option<&LineageTrace>) -> Option<RowTraceState> {
    let trace = trace?;
    Some(if trace.rows.contains(&row_ix) {
        RowTraceState::Lit
    } else {
        RowTraceState::Dim
    })
}

/// Single source of truth for a commit row's text opacity (`0.32` for muted
/// base-update merges, `0.5` for generic muted merges, `1.0` otherwise; #458,
/// #527), shared by `render_row` and headless test probes.
pub fn row_text_opacity(
    commit: &GraphCommit,
    base_updates: &HashSet<String>,
    mute_merges: bool,
    mute_base_update_merges: bool,
) -> f32 {
    if should_mute_base_update_merge(&commit.oid, base_updates, mute_base_update_merges) {
        0.32
    } else if mute_merges && commit.parents.len() > 1 {
        0.5
    } else {
        1.0
    }
}

// ── Column widths, gutter sizing and viewport anchor (#341, #402, #1082) ───

pub const GRAPH_COL_RESIZE: ResizeSize = ResizeSize {
    min: 28.0,
    max: 800.0,
    default: 56.0,
};
pub const AUTHOR_COL_RESIZE: ResizeSize = ResizeSize {
    min: 60.0,
    max: 320.0,
    default: 120.0,
};
pub const DATE_COL_RESIZE: ResizeSize = ResizeSize {
    min: 56.0,
    max: 220.0,
    default: 84.0,
};
/// The row font the Date column default is sized for (`--font-size-body`,
/// `GitGraphCommitRow.svelte` `.commit-row`; `git-graph-view.ts`
/// `GRAPH_ROW_FONT_PX`).
pub const GRAPH_ROW_FONT_PX: f32 = 14.0;
/// The widest glyph advance the Date default assumes (`GRAPH_WIDEST_GLYPH_EM`).
const GRAPH_WIDEST_GLYPH_EM: f32 = 0.6;

/// The Date column's default width (`graphDateColumnDefault`, #2101): the
/// longest short date of any month (day 28, year included) at the widest
/// glyph advance, plus 4px, within the column's resize range. A fixed 84px
/// wrapped "17 Nov 2026" and sat 13-21px off the WebView's column.
pub fn date_column_default(locale: DateLocale) -> f32 {
    // Far enough from `now` that no date reads as an age.
    let now_ms = 4_102_444_800_000;
    let widest = (1..=12)
        .map(|month| {
            let day = days_from_civil(2026, month, 28);
            format_graph_date_locale(day * 86_400, now_ms, locale)
                .chars()
                .count()
        })
        .max()
        .unwrap_or(0);
    let width = (widest as f32 * GRAPH_ROW_FONT_PX * GRAPH_WIDEST_GLYPH_EM).ceil() + 4.0;
    DATE_COL_RESIZE.clamp(width)
}

pub const COMMIT_COL_WIDTH: f32 = 60.0;
pub const PARENT_COL_WIDTH: f32 = 120.0;

/// Automatic lane-derived graph clip width before any manual resize
/// (`GitGraphView.svelte` `graphWidth`: `max(2, laneCount) * LANE_WIDTH`).
pub fn auto_graph_width(lane_count: usize, lane_width: f32) -> f32 {
    GRAPH_COL_RESIZE.clamp(lane_width * lane_count.max(2) as f32)
}

/// The lane column's outer width: the clip plus the row's 10px left padding
/// and 2px (rows start their text at `graphWidth + 20` after the 8px gap;
/// the inline card's `margin-left` is `graphWidth + 12`).
pub const GRAPH_LANES_EXTRA: f32 = 12.0;
/// Where the lane clip starts (`.graph-clip { left: 10px }`).
pub const GRAPH_CLIP_LEFT: f32 = 10.0;

/// Centre x of `lane` in device pixels, measured from the lane column's
/// left edge. One unrounded formula, `(10 + (lane + 1/2) * lane_width) *
/// scale`: the SVG scales as a whole, so at 140% a 14px lane is 19.6px
/// wide. Rounding the lane width to 20 drifted lane 3 by 1.2px and made the
/// S-curves between lanes read wider than the WebView's.
pub fn lane_centre_x(lane: usize, lane_width: f32, scale: f32) -> f32 {
    (GRAPH_CLIP_LEFT + lane_width * (lane as f32 + 0.5)) * scale
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphColumnWidths {
    pub graph: f32,
    pub author: Option<f32>,
    pub date: Option<f32>,
    pub commit: bool,
    pub parent: bool,
}

/// `minimumGraphTableWidth` (`git-graph-view.ts`): narrowest table keeping a
/// usable message region and every visible metadata column.
pub fn minimum_graph_table_width(columns: &GraphColumnWidths) -> f32 {
    columns.graph
        + 20.0
        + 14.0
        + 160.0
        + columns.author.map_or(0.0, |w| w + 8.0)
        + columns.date.map_or(0.0, |w| w + 8.0)
        + if columns.commit {
            COMMIT_COL_WIDTH + 16.0
        } else {
            0.0
        }
        + if columns.parent {
            PARENT_COL_WIDTH + 16.0
        } else {
            0.0
        }
}

/// Position already covered by an anchored references menu (#1082).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphViewportPosition {
    pub top: f32,
    pub left: f32,
}

/// `graphViewportMoved` (#1082): duplicate scroll deliveries at the same
/// position do not dismiss an anchored menu; real movement does.
pub fn graph_viewport_moved(anchor: GraphViewportPosition, current: GraphViewportPosition) -> bool {
    (anchor.top - current.top).abs() > 0.5 || (anchor.left - current.left).abs() > 0.5
}

// ── Rows and dates ──────────────────────────────────────────────────────────

/// Id of the synthetic working-tree row.
pub const UNCOMMITTED_OID: &str = "*";

/// `withUncommittedRow`: an "Uncommitted Changes (N)" row above HEAD when the
/// tree is dirty, HEAD is loaded and no file-path filter narrows history.
pub fn with_uncommitted_row(
    commits: &[GraphCommit],
    working_changes: usize,
    head_oid: Option<&str>,
    file_path: &str,
    now_ms: i64,
) -> Vec<GraphCommit> {
    let Some(head) = head_oid.filter(|_| working_changes > 0 && file_path.trim().is_empty()) else {
        return commits.to_vec();
    };
    let mut rows = Vec::with_capacity(commits.len() + 1);
    rows.push(GraphCommit {
        oid: UNCOMMITTED_OID.into(),
        short_oid: UNCOMMITTED_OID.into(),
        parents: vec![head.to_string()],
        author_name: "*".into(),
        author_email: String::new(),
        author_time: now_ms.div_euclid(1000),
        summary: format!("Uncommitted Changes ({working_changes})"),
        stash: None,
    });
    rows.extend_from_slice(commits);
    rows
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Civil (year, month 1-12, day) of a Unix day number (Howard Hinnant).
/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Locale-aware short date formatting matching `Intl.DateTimeFormat(undefined,
/// { year: "numeric", month: "short", day: "numeric" })` across English and
/// non-English locales (PS-43d). Pure tag parsing only; reading the process
/// environment or OS region lives in `model::git_graph::system_date_locale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateLocale {
    EnUs,
    EnDayFirst,
    De,
    Fr,
    Es,
    It,
    Pt,
    Nl,
    Pl,
    Ru,
    Uk,
    Sv,
    Da,
    Nb,
    Fi,
    Cs,
    Tr,
    Ja,
    Zh,
    Ko,
}

impl DateLocale {
    /// Parses a POSIX or BCP-47 locale tag (`fr_FR.UTF-8`, `de-DE`, `ja_JP`,
    /// `en_AU`, `C`, `""`).
    pub fn of_locale(name: &str) -> DateLocale {
        let tag = name
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .replace('-', "_")
            .to_ascii_lowercase();
        if matches!(
            tag.as_str(),
            "" | "c"
                | "posix"
                | "en"
                | "en_us"
                | "en_ca"
                | "en_ph"
                | "en_um"
                | "en_as"
                | "en_gu"
                | "en_pr"
                | "en_vi"
        ) {
            return DateLocale::EnUs;
        }
        let lang = tag.split('_').next().unwrap_or("");
        match lang {
            "en" => DateLocale::EnDayFirst,
            "de" => DateLocale::De,
            "fr" => DateLocale::Fr,
            "es" => DateLocale::Es,
            "it" => DateLocale::It,
            "pt" => DateLocale::Pt,
            "nl" => DateLocale::Nl,
            "pl" => DateLocale::Pl,
            "ru" => DateLocale::Ru,
            "uk" => DateLocale::Uk,
            "sv" => DateLocale::Sv,
            "da" => DateLocale::Da,
            "nb" | "no" | "nn" => DateLocale::Nb,
            "fi" => DateLocale::Fi,
            "cs" => DateLocale::Cs,
            "tr" => DateLocale::Tr,
            "ja" => DateLocale::Ja,
            "zh" => DateLocale::Zh,
            "ko" => DateLocale::Ko,
            _ => DateLocale::EnDayFirst,
        }
    }
}

/// Locale-aware `formatGraphDate` (PS-43d): commits from the same day read as
/// an age ("5m", #389, #458); older ones as the locale's short date.
pub fn format_graph_date_locale(unix_seconds: i64, now_ms: i64, locale: DateLocale) -> String {
    let day = unix_seconds.div_euclid(86_400);
    let today = now_ms.div_euclid(1000).div_euclid(86_400);
    if day == today {
        return compact_relative_time(now_ms - unix_seconds * 1000);
    }
    let (y, m, d) = civil_from_days(day);
    let mi = (m - 1) as usize;
    const DE: [&str; 12] = [
        "Jan.",
        "Feb.",
        "M\u{00e4}rz",
        "Apr.",
        "Mai",
        "Juni",
        "Juli",
        "Aug.",
        "Sept.",
        "Okt.",
        "Nov.",
        "Dez.",
    ];
    const FR: [&str; 12] = [
        "janv.",
        "f\u{00e9}vr.",
        "mars",
        "avr.",
        "mai",
        "juin",
        "juil.",
        "ao\u{00fb}t",
        "sept.",
        "oct.",
        "nov.",
        "d\u{00e9}c.",
    ];
    const ES: [&str; 12] = [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
    ];
    const IT: [&str; 12] = [
        "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
    ];
    const PT: [&str; 12] = [
        "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.",
        "dez.",
    ];
    const NL: [&str; 12] = [
        "jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
    ];
    const PL: [&str; 12] = [
        "sty",
        "lut",
        "mar",
        "kwi",
        "maj",
        "cze",
        "lip",
        "sie",
        "wrz",
        "pa\u{017a}",
        "lis",
        "gru",
    ];
    const RU: [&str; 12] = [
        "\u{044f}\u{043d}\u{0432}.",
        "\u{0444}\u{0435}\u{0432}\u{0440}.",
        "\u{043c}\u{0430}\u{0440}.",
        "\u{0430}\u{043f}\u{0440}.",
        "\u{043c}\u{0430}\u{044f}",
        "\u{0438}\u{044e}\u{043d}.",
        "\u{0438}\u{044e}\u{043b}.",
        "\u{0430}\u{0432}\u{0433}.",
        "\u{0441}\u{0435}\u{043d}\u{0442}.",
        "\u{043e}\u{043a}\u{0442}.",
        "\u{043d}\u{043e}\u{044f}\u{0431}.",
        "\u{0434}\u{0435}\u{043a}.",
    ];
    const UK: [&str; 12] = [
        "\u{0441}\u{0456}\u{0447}.",
        "\u{043b}\u{044e}\u{0442}.",
        "\u{0431}\u{0435}\u{0440}.",
        "\u{043a}\u{0432}\u{0456}\u{0442}.",
        "\u{0442}\u{0440}\u{0430}\u{0432}.",
        "\u{0447}\u{0435}\u{0440}\u{0432}.",
        "\u{043b}\u{0438}\u{043f}.",
        "\u{0441}\u{0435}\u{0440}\u{043f}.",
        "\u{0432}\u{0435}\u{0440}.",
        "\u{0436}\u{043e}\u{0432}\u{0442}.",
        "\u{043b}\u{0438}\u{0441}\u{0442}.",
        "\u{0433}\u{0440}\u{0443}\u{0434}.",
    ];
    const SV: [&str; 12] = [
        "jan.", "feb.", "mars", "apr.", "maj", "juni", "juli", "aug.", "sep.", "okt.", "nov.",
        "dec.",
    ];
    const DA: [&str; 12] = [
        "jan.", "feb.", "mar.", "apr.", "maj", "jun.", "jul.", "aug.", "sep.", "okt.", "nov.",
        "dec.",
    ];
    const NB: [&str; 12] = [
        "jan.", "feb.", "mar.", "apr.", "mai", "jun.", "jul.", "aug.", "sep.", "okt.", "nov.",
        "des.",
    ];
    const FI: [&str; 12] = [
        "tammik.",
        "helmik.",
        "maalisk.",
        "huhtik.",
        "toukok.",
        "kes\u{00e4}k.",
        "hein\u{00e4}k.",
        "elok.",
        "syysk.",
        "lokak.",
        "marrask.",
        "jouluk.",
    ];
    const CS: [&str; 12] = [
        "led",
        "\u{00fa}no",
        "b\u{0159}e",
        "dub",
        "kv\u{011b}",
        "\u{010d}vn",
        "\u{010d}vc",
        "srp",
        "z\u{00e1}\u{0159}",
        "\u{0159}\u{00ed}j",
        "lis",
        "pro",
    ];
    const TR: [&str; 12] = [
        "Oca",
        "\u{015e}ub",
        "Mar",
        "Nis",
        "May",
        "Haz",
        "Tem",
        "A\u{011f}u",
        "Eyl",
        "Eki",
        "Kas",
        "Ara",
    ];
    match locale {
        DateLocale::EnUs => format!("{} {d}, {y}", MONTHS[mi]),
        DateLocale::EnDayFirst => {
            let month = if m == 9 { "Sept" } else { MONTHS[mi] };
            format!("{d} {month} {y}")
        }
        DateLocale::De => format!("{d}. {} {y}", DE[mi]),
        DateLocale::Fr => format!("{d} {} {y}", FR[mi]),
        DateLocale::Es => format!("{d} {} {y}", ES[mi]),
        DateLocale::It => format!("{d} {} {y}", IT[mi]),
        DateLocale::Pt => format!("{d} de {} de {y}", PT[mi]),
        DateLocale::Nl => format!("{d} {} {y}", NL[mi]),
        DateLocale::Pl => format!("{d} {} {y}", PL[mi]),
        DateLocale::Ru => format!("{d} {} {y}", RU[mi]),
        DateLocale::Uk => format!("{d} {} {y}", UK[mi]),
        DateLocale::Sv => format!("{d} {} {y}", SV[mi]),
        DateLocale::Da => format!("{d}. {} {y}", DA[mi]),
        DateLocale::Nb => format!("{d}. {} {y}", NB[mi]),
        DateLocale::Fi => format!("{d}. {} {y}", FI[mi]),
        DateLocale::Cs => format!("{d}. {} {y}", CS[mi]),
        DateLocale::Tr => format!("{d} {} {y}", TR[mi]),
        DateLocale::Ja | DateLocale::Zh => format!("{y}\u{5e74}{m}\u{6708}{d}\u{65e5}"),
        DateLocale::Ko => format!("{y}\u{b144} {m}\u{c6d4} {d}\u{c77c}"),
    }
}

// ── Palette targets (#520, #1236) ───────────────────────────────────────────

/// Recent hash targets stay useful without flooding the palette.
pub const MAX_PALETTE_COMMIT_TARGETS: usize = 50;

/// What a dynamic Git palette row does when run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    CheckoutBranch(String),
    MergeBranch(String),
    CheckoutCommit(String),
    CherryPick(String),
    Rebase(String),
    JumpToCommit(String),
    StashApply(String),
    StashPop(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteTarget {
    /// Stable id (`git.palette.checkout.branch.<name>`), for de-duplication.
    pub id: String,
    pub label: String,
    pub action: PaletteAction,
}

/// `graphPaletteTargets` + `registerGitPaletteTargets`: local branches
/// (sorted, unique), the 50 most recent non-stash commits, the stash rows.
pub fn palette_targets(local_branches: &[String], commits: &[GraphCommit]) -> Vec<PaletteTarget> {
    let mut out = Vec::new();
    let mut branches: Vec<&String> = local_branches.iter().collect();
    branches.sort();
    branches.dedup();
    for b in branches {
        out.push(PaletteTarget {
            id: format!("checkout.branch.{b}"),
            label: format!("Git: Checkout Branch {b}"),
            action: PaletteAction::CheckoutBranch(b.clone()),
        });
        out.push(PaletteTarget {
            id: format!("merge.{b}"),
            label: format!("Git: Merge Branch {b}"),
            action: PaletteAction::MergeBranch(b.clone()),
        });
    }
    for c in commits
        .iter()
        .filter(|c| c.oid != UNCOMMITTED_OID)
        .take(MAX_PALETTE_COMMIT_TARGETS)
        .filter(|c| c.stash.is_none())
    {
        let label = format!("{} \u{2014} {}", c.short_oid, c.summary);
        let oid = &c.oid;
        out.push(PaletteTarget {
            id: format!("checkout.commit.{oid}"),
            label: format!("Git: Checkout Commit {label}"),
            action: PaletteAction::CheckoutCommit(oid.clone()),
        });
        out.push(PaletteTarget {
            id: format!("cherry-pick.{oid}"),
            label: format!("Git: Cherry-pick {label}"),
            action: PaletteAction::CherryPick(oid.clone()),
        });
        out.push(PaletteTarget {
            id: format!("rebase.{oid}"),
            label: format!("Git: Rebase onto {label}"),
            action: PaletteAction::Rebase(oid.clone()),
        });
        out.push(PaletteTarget {
            id: format!("jump.{oid}"),
            label: format!("Git: Jump to Commit {label}"),
            action: PaletteAction::JumpToCommit(oid.clone()),
        });
    }
    for c in commits {
        let Some(sel) = &c.stash else { continue };
        let label = format!("{sel} \u{2014} {}", c.summary);
        out.push(PaletteTarget {
            id: format!("stash-apply.{sel}"),
            label: format!("Git: Apply Stash {label}"),
            action: PaletteAction::StashApply(sel.clone()),
        });
        out.push(PaletteTarget {
            id: format!("stash-pop.{sel}"),
            label: format!("Git: Pop Stash {label}"),
            action: PaletteAction::StashPop(sel.clone()),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::pitched_row_height;

    #[test]
    fn pitched_rows_stack_at_the_fractional_pitch() {
        let tops = |scale: f32, n: usize| -> Vec<f32> {
            (0..n)
                .scan(0.0, |at, k| {
                    let top = *at;
                    *at += pitched_row_height(k, 28., scale);
                    Some(top)
                })
                .collect()
        };
        for (k, top) in tops(1.4, 5000).into_iter().enumerate() {
            assert!((top - k as f32 * 39.2).abs() <= 0.5, "row {k} at {top}");
        }
        assert_eq!(pitched_row_height(7, 28., 1.0), 28.0);
    }

    use super::*;

    fn c(oid: &str, parents: &[&str]) -> GraphCommit {
        GraphCommit {
            oid: oid.into(),
            short_oid: oid.chars().take(7).collect(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author_name: "a".into(),
            author_email: String::new(),
            author_time: 0,
            summary: format!("{oid} summary"),
            stash: None,
        }
    }

    fn stash(oid: &str, base: &str, sel: &str) -> GraphCommit {
        GraphCommit {
            stash: Some(sel.into()),
            ..c(oid, &[base])
        }
    }

    fn lanes(l: &GraphLayout) -> Vec<usize> {
        l.vertices.iter().map(|v| v.lane).collect()
    }

    /// Every line advances one row per point: no gaps.
    fn assert_continuous(l: &GraphLayout) {
        for line in &l.branches {
            for w in line.points.windows(2) {
                assert_eq!(w[1].row, w[0].row + 1, "gap in {line:?}");
            }
        }
    }

    #[test]
    fn linear_history_is_one_lane_one_colour_one_line() {
        let l = assign_layout(&[c("c3", &["c2"]), c("c2", &["c1"]), c("c1", &[])], None);
        assert_eq!(l.lane_count, 1);
        assert_eq!(lanes(&l), [0, 0, 0]);
        assert!(l.branches.iter().any(|b| b.points.len() == 3));
        let colors: HashSet<_> = l.vertices.iter().map(|v| v.color).collect();
        assert_eq!(colors.len(), 1);
        assert_continuous(&l);
    }

    #[test]
    fn checked_out_line_is_pinned_to_lane_zero() {
        let commits = [
            c("feature2", &["base"]),
            c("main2", &["main1"]),
            c("main1", &["base"]),
            c("base", &[]),
        ];
        assert_eq!(lanes(&assign_layout(&commits, Some("main2"))), [1, 0, 0, 0]);
        assert_eq!(
            lanes(&assign_layout(&commits, Some("feature2"))),
            [0, 1, 1, 0]
        );
    }

    #[test]
    fn detached_head_line_is_pinned_to_lane_zero() {
        let l = assign_layout(
            &[
                c("branchTip", &["base"]),
                c("detached", &["detachedParent"]),
                c("detachedParent", &["base"]),
                c("base", &[]),
            ],
            Some("detached"),
        );
        assert_eq!(lanes(&l), [1, 0, 0, 0]);
    }

    #[test]
    fn working_tree_row_joining_head_keeps_lane_zero() {
        let l = assign_layout(
            &[
                c("uncommitted", &["head"]),
                c("otherTip", &["base"]),
                c("head", &["parent"]),
                c("otherMiddle", &["base"]),
                c("parent", &["base"]),
                c("base", &[]),
            ],
            Some("head"),
        );
        let line = l
            .branches
            .iter()
            .find(|b| b.points[0].row == 0 && b.points.last().unwrap().row == 5)
            .expect("line from the working row to base");
        let tail: Vec<usize> = line.points[2..].iter().map(|p| p.lane).collect();
        assert_eq!(tail, [0, 0, 0, 0]);
    }

    #[test]
    fn merge_routes_into_a_second_lane_and_joins_at_the_fork() {
        let l = assign_layout(
            &[
                c("m3", &["m2", "f2"]),
                c("f2", &["base"]),
                c("m2", &["base"]),
                c("base", &[]),
            ],
            None,
        );
        assert_eq!(l.lane_count, 2);
        assert_eq!(lanes(&l), [0, 1, 0, 0]);
        assert_ne!(l.vertices[1].color, l.vertices[0].color);
        assert_continuous(&l);
        // #368: f2's first-parent edge into base keeps f2's colour.
        let edge = l
            .branches
            .iter()
            .find(|b| b.points[0].row == 1 && b.points.last().unwrap().row == 3)
            .unwrap();
        assert_eq!(edge.color, l.vertices[1].color);
    }

    #[test]
    fn uncoloured_tip_joining_an_existing_branch_gets_its_own_colour() {
        let l = assign_layout(
            &[c("m2", &["base"]), c("tip", &["base"]), c("base", &[])],
            None,
        );
        assert_ne!(l.vertices[1].color, l.vertices[0].color);
    }

    #[test]
    fn colours_are_reused_after_a_branch_ends_and_distinct_while_concurrent() {
        let l = assign_layout(
            &[
                c("a2", &["a1"]),
                c("a1", &[]),
                c("b2", &["b1"]),
                c("b1", &[]),
            ],
            None,
        );
        assert_eq!(l.vertices[0].color, 0);
        assert_eq!(l.vertices[2].color, 0);
        let l = assign_layout(
            &[c("tipA", &["base"]), c("tipB", &["base"]), c("base", &[])],
            None,
        );
        assert_ne!(l.vertices[0].color, l.vertices[1].color);
    }

    #[test]
    fn octopus_merge_routes_one_edge_per_extra_parent() {
        let l = assign_layout(
            &[
                c("m", &["p1", "p2", "p3"]),
                c("p1", &[]),
                c("p2", &[]),
                c("p3", &[]),
            ],
            None,
        );
        assert_eq!(
            l.branches.iter().filter(|b| b.points[0].row == 0).count(),
            3
        );
        assert_continuous(&l);
    }

    #[test]
    fn criss_cross_merges_stay_in_valid_lanes() {
        let l = assign_layout(
            &[
                c("a2", &["a1", "b1"]),
                c("b2", &["b1", "a1"]),
                c("a1", &["base"]),
                c("b1", &["base"]),
                c("base", &[]),
            ],
            None,
        );
        assert_continuous(&l);
        assert!(l.vertices.iter().all(|v| v.lane < l.lane_count));
    }

    #[test]
    fn a_long_edge_keeps_its_lane_and_crosses_only_at_its_destination() {
        let l = assign_layout(
            &[
                c("m", &["p", "q", "f"]),
                c("a", &[]),
                c("q", &[]),
                c("b", &[]),
                c("f", &[]),
                c("p", &[]),
            ],
            None,
        );
        let edge = l
            .branches
            .iter()
            .find(|b| b.points[0].row == 0 && b.points.last().unwrap().row == 4)
            .unwrap();
        let mid = &edge.points[1..edge.points.len() - 1];
        let mid_lanes: HashSet<_> = mid.iter().map(|p| p.lane).collect();
        assert_eq!(mid_lanes.len(), 1, "no staircase drift");
        assert_eq!(edge.points.last().unwrap().lane, l.vertices[4].lane);
        assert_ne!(mid[0].lane, l.vertices[4].lane);
        assert_continuous(&l);
    }

    #[test]
    fn empty_input_and_parents_outside_the_page_are_tolerated() {
        let l = assign_layout(&[], None);
        assert_eq!(l.lane_count, 1);
        assert!(l.vertices.is_empty() && l.branches.is_empty());
        let l = assign_layout(&[c("tip", &["not-loaded"])], None);
        assert_eq!(l.vertices[0].lane, 0);
        // A head oid that is not loaded pins nothing.
        let l = assign_layout(&[c("a", &[])], Some("missing"));
        assert_eq!(lanes(&l), [0]);
    }

    #[test]
    fn three_hundred_rows_of_random_topology_stay_valid() {
        let mut seed: u64 = 42;
        let mut rand = || {
            seed = (seed * 1_103_515_245 + 12_345) % (1 << 31);
            seed as f64 / (1u64 << 31) as f64
        };
        let mut commits = Vec::new();
        for i in 0..300usize {
            let mut parents = Vec::new();
            let max_parent = 299.min(i + 1 + (rand() * 10.0) as usize);
            if i < 299 {
                parents.push(format!("c{}", 299.min(i + 1 + (rand() * 5.0) as usize)));
            }
            if rand() > 0.8 && max_parent > i + 1 {
                parents.push(format!("c{max_parent}"));
            }
            commits.push(GraphCommit {
                parents,
                ..c(&format!("c{i}"), &[])
            });
        }
        let l = assign_layout(&commits, None);
        assert_eq!(l.vertices.len(), 300);
        assert_continuous(&l);
        assert!(l.vertices.iter().all(|v| v.lane < l.lane_count));
        // Row geometry covers every line piece exactly twice (both halves).
        let g = row_geometry(&l, commits.len(), None);
        let halves: usize = g
            .iter()
            .map(|r| r.from_above.len() + r.to_below.len())
            .sum();
        let pieces: usize = l.branches.iter().map(|b| b.points.len() - 1).sum();
        assert_eq!(halves, 2 * pieces);
    }

    #[test]
    fn row_geometry_splits_a_lane_change_across_both_rows() {
        let l = assign_layout(
            &[
                c("m3", &["m2", "f2"]),
                c("f2", &["base"]),
                c("m2", &["base"]),
                c("base", &[]),
            ],
            None,
        );
        let g = row_geometry(&l, 4, None);
        assert!(g[0]
            .to_below
            .iter()
            .any(|s| s.from_lane == 0 && s.to_lane == 1));
        assert!(g[1]
            .from_above
            .iter()
            .any(|s| s.from_lane == 0 && s.to_lane == 1));
        assert!(g[3].to_below.is_empty());
    }

    /// GG3-7 (`splitUncommittedLine`, `GitGraphLanes.svelte`): the line
    /// leaving Uncommitted Changes runs grey and dashed down to HEAD's row
    /// and in its own colour below it; no other line is dirty, and without
    /// the synthetic row nothing is.
    #[test]
    fn the_uncommitted_connector_is_dirty_down_to_head_only() {
        let mut rows = vec![
            c("f1", &["base"]),
            c("head", &["mid"]),
            c("mid", &["base"]),
            c("base", &[]),
        ];
        rows = with_uncommitted_row(&rows, 2, Some("head"), "", 0);
        let l = assign_layout(&rows, Some("head"));
        let connector = uncommitted_connector(&l, &rows, Some("head")).expect("a connector");
        let line = &l.branches[connector.0];
        assert_eq!(line.points[0].row, 0, "it leaves the synthetic row");
        let g = row_geometry(&l, rows.len(), Some(connector));
        // Rows 0..=2: synthetic, f1, head. HEAD sits at row 2.
        let dirty_rows: Vec<usize> = (0..rows.len())
            .filter(|&r| g[r].to_below.iter().any(|s| s.dirty))
            .collect();
        assert_eq!(dirty_rows, [0, 1], "pieces from the synthetic row to HEAD");
        assert!(
            g[2].from_above.iter().any(|s| s.dirty),
            "the connector ends at HEAD's dot"
        );
        assert!(
            g[2].to_below.iter().all(|s| !s.dirty) && g[3].to_below.iter().all(|s| !s.dirty),
            "below HEAD the line takes its colour"
        );
        assert!(
            g[1].to_below.iter().any(|s| !s.dirty),
            "f1's own line beside the connector is not dirty"
        );

        // HEAD missing from the rows: the first segment alone (`Math.max(1, -1)`).
        let (line_ix, split) = uncommitted_connector(&l, &rows, Some("gone")).unwrap();
        assert_eq!((line_ix, split), (connector.0, 1));
        // No synthetic row, no connector.
        let plain = &rows[1..];
        let l2 = assign_layout(plain, Some("head"));
        assert_eq!(uncommitted_connector(&l2, plain, Some("head")), None);
        assert!(row_geometry(&l2, plain.len(), None).iter().all(|r| r
            .from_above
            .iter()
            .chain(&r.to_below)
            .all(|s| !s.dirty)));

        // Dirty pieces stroke grey and dashed; the rest in their colour.
        let dirty = g[0].to_below.iter().find(|s| s.dirty).copied().unwrap();
        let style = segment_style(&dirty, None);
        assert_eq!(
            (style.rgb, style.dashed, style.alpha),
            (0x808080, true, 1.0)
        );
        let clean = g[2].to_below[0];
        assert_eq!(
            segment_style(&clean, None),
            SegmentStyle {
                rgb: palette_color(clean.color),
                alpha: 1.0,
                dashed: false
            }
        );
        assert_eq!(segment_style(&dirty, Some(false)).alpha, 0.16, "dimmed");
        assert!(!segment_style(&dirty, Some(true)).dashed, "a lit connector");
    }

    /// Golden values from the WebView's `avatarFallback` (run under bun,
    /// 2026-12-08): the same initial and palette slot for every input.
    #[test]
    fn avatar_fallbacks_match_the_webview() {
        let cases = [
            ("Parity Bot", "parity@example.com", "P", 0x16a34a),
            ("  Ada Lovelace ", "ADA@Example.COM", "A", 0x0d9488),
            ("", "", "?", 0xdb2777),
            ("", "zoe@x.io", "Z", 0xdb2777),
            ("Željko Ívan", "z@x", "Ž", 0xc026d3),
            ("ßeta", "b@x", "SS", 0x0891b2),
            ("李雷", "li@x", "李", 0x4f46e5),
            ("Test User", "test@example.com", "T", 0x4f46e5),
        ];
        for (name, email, initial, color) in cases {
            assert_eq!(
                avatar_fallback(name, email),
                AvatarFallback {
                    initial: initial.into(),
                    color
                },
                "{name:?} <{email}>"
            );
        }
        // Huge input: still one initial and a palette colour.
        let long = "x".repeat(100_000);
        let a = avatar_fallback(&long, &long);
        assert_eq!(a.initial, "X");
        assert!(AVATAR_COLORS.contains(&a.color));
    }

    #[test]
    fn stepping_follows_first_parents_and_skips_other_lines_and_stashes() {
        let rows = [
            c("m3", &["m2", "f2"]),
            c("f2", &["base"]),
            stash("s", "m2", "stash@{0}"),
            c("m2", &["base"]),
            c("base", &[]),
        ];
        assert_eq!(step_on_branch_line(&rows, 0, LineDirection::Older), Some(3));
        assert_eq!(step_on_branch_line(&rows, 3, LineDirection::Newer), Some(0));
        assert_eq!(step_on_branch_line(&rows, 1, LineDirection::Older), Some(4));
        // Nearest first-parent child above base is m2, not f2.
        assert_eq!(step_on_branch_line(&rows, 4, LineDirection::Newer), Some(3));
        // Off a stash: down to its base.
        assert_eq!(step_on_branch_line(&rows, 2, LineDirection::Older), Some(3));
        assert_eq!(step_on_branch_line(&rows, 0, LineDirection::Newer), None);
        assert_eq!(step_on_branch_line(&rows, 4, LineDirection::Older), None);
        assert_eq!(step_on_branch_line(&rows, 99, LineDirection::Older), None);
        // A parent off the page is not a target.
        assert_eq!(
            step_on_branch_line(&[c("a", &["gone"])], 0, LineDirection::Older),
            None
        );
    }

    fn d(kind: RefKind, name: &str) -> RefDecoration {
        RefDecoration {
            kind,
            name: name.into(),
        }
    }

    #[test]
    fn ref_chips_group_tracking_remotes_and_mark_only_the_checked_out_branch() {
        let chips = group_ref_chips(
            &[
                d(RefKind::LocalBranch, "main"),
                d(RefKind::RemoteBranch, "origin/main"),
                d(RefKind::RemoteBranch, "upstream/main"),
                d(RefKind::RemoteBranch, "origin/feat/nested"),
                d(RefKind::Tag, "v1.0.0"),
            ],
            None,
        );
        assert_eq!(
            chips.heads,
            [HeadChip {
                name: "main".into(),
                remotes: vec!["origin".into(), "upstream".into()],
                active: false
            }]
        );
        assert_eq!(
            chips.remotes,
            [RemoteChip {
                name: "origin/feat/nested".into(),
                remote: "origin".into(),
                branch: "feat/nested".into()
            }]
        );
        assert_eq!(chips.tags, ["v1.0.0"]);
        assert!(!chips.is_head);

        let chips = group_ref_chips(
            &[
                d(RefKind::Head, "HEAD"),
                d(RefKind::LocalBranch, "release"),
                d(RefKind::LocalBranch, "main"),
            ],
            Some("main"),
        );
        assert!(chips.is_head);
        assert_eq!(chips.heads[0].name, "main");
        assert!(chips.heads[0].active);
        assert_eq!(chips.heads.iter().filter(|h| h.active).count(), 1);

        // Detached: the HEAD tint stays but no chip is current.
        let chips = group_ref_chips(
            &[d(RefKind::Head, "HEAD"), d(RefKind::LocalBranch, "main")],
            None,
        );
        assert!(chips.is_head && chips.heads.iter().all(|h| !h.active));
        assert_eq!(group_ref_chips(&[], None), RefChips::default());
    }

    #[test]
    fn detached_indicator_only_while_detached() {
        assert_eq!(detached_head_indicator(false, Some("abc")), None);
        let (label, title) = detached_head_indicator(true, Some("1a2b3c4d5e")).unwrap();
        assert_eq!(label, "DETACHED HEAD @ 1a2b3c4");
        assert!(title.contains("at 1a2b3c4"));
        assert_eq!(
            detached_head_indicator(true, None).unwrap().0,
            "DETACHED HEAD"
        );
    }

    fn entry(name: &str, remote: bool) -> BranchEntry {
        BranchEntry {
            name: name.into(),
            remote,
        }
    }

    #[test]
    fn remote_only_branches_and_the_walk_query() {
        let list = [
            entry("main", false),
            entry("origin/main", true),
            entry("origin/feat/x", true),
            entry("origin/feat/x", true),
        ];
        assert_eq!(remote_only_branch_names(&list), ["origin/feat/x"]);
        let q = branch_walk_query(&list, None, true);
        assert_eq!(q.branches, None);
        assert_eq!(q.exclude, Some(vec!["origin/feat/x".to_string()]));
        // An empty list subtracts nothing.
        assert_eq!(branch_walk_query(&[], None, true), BranchQuery::default());
        let sel = vec!["main".to_string()];
        assert_eq!(
            branch_walk_query(&list, Some(&sel), false).branches,
            Some(sel)
        );
    }

    #[test]
    fn filter_toggles_collapse_back_to_all() {
        let all: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let f = toggle_branch_in_filter(None, &all, "b").unwrap();
        assert_eq!(f, ["a", "c"]);
        assert_eq!(toggle_branch_in_filter(Some(&f), &all, "b"), None);
        assert_eq!(toggle_all_branches(None), Some(vec![]));
        assert_eq!(toggle_all_branches(Some(&[])), None);
        assert!(is_branch_shown("a", None, false));
        assert!(!is_branch_shown("a", None, true));
        assert!(!is_branch_shown("b", Some(&f), false));
        let list = [entry("Main", false), entry("origin/dev", true)];
        assert_eq!(filter_branches_by_query(&list, "MAI").len(), 1);
    }

    #[test]
    fn uncommitted_row_only_when_dirty_head_loaded_and_unfiltered() {
        let rows = [c("h", &[])];
        let with = with_uncommitted_row(&rows, 2, Some("h"), "", 5_000);
        assert_eq!(with.len(), 2);
        assert_eq!(with[0].summary, "Uncommitted Changes (2)");
        assert_eq!(with[0].parents, ["h"]);
        assert_eq!(with_uncommitted_row(&rows, 0, Some("h"), "", 0).len(), 1);
        assert_eq!(with_uncommitted_row(&rows, 2, None, "", 0).len(), 1);
        assert_eq!(
            with_uncommitted_row(&rows, 2, Some("h"), "a.txt", 0).len(),
            1
        );
    }

    #[test]
    fn dates_are_relative_today_and_calendar_dates_before() {
        let now_ms = 1_764_936_000_000; // 2025-12-05 12:00 UTC
        let us = DateLocale::EnUs;
        assert_eq!(
            format_graph_date_locale(1_764_936_000 - 300, now_ms, us),
            "5m"
        );
        assert_eq!(
            format_graph_date_locale(1_764_936_000 - 86_400, now_ms, us),
            "Dec 4, 2025"
        );
        assert_eq!(format_graph_date_locale(0, now_ms, us), "Jan 1, 1970");
        assert_eq!(
            format_graph_date_locale(951_782_400, now_ms, us),
            "Feb 29, 2000"
        );
    }

    /// The parity report: the WebView under en_AU wrote "17 Nov 2026"
    /// where GPUI wrote "Nov 17, 2026" (`Intl.DateTimeFormat(undefined)`
    /// follows the system locale).
    #[test]
    fn dates_follow_the_locales_order() {
        let now_ms = 1_764_936_000_000;
        let au = DateLocale::of_locale("en_AU.UTF-8");
        assert_eq!(au, DateLocale::EnDayFirst);
        assert_eq!(
            format_graph_date_locale(1_763_337_600, now_ms, au),
            "17 Nov 2025"
        );
        assert_eq!(
            format_graph_date_locale(1_757_000_000, now_ms, au),
            "4 Sept 2025"
        );
        assert_eq!(
            format_graph_date_locale(1_764_936_000 - 300, now_ms, au),
            "5m"
        );
        for us in [
            "en_US.UTF-8",
            "en-US",
            "en_CA.UTF-8",
            "C",
            "POSIX",
            "C.UTF-8",
            "",
        ] {
            assert_eq!(DateLocale::of_locale(us), DateLocale::EnUs, "{us:?}");
        }
        assert_eq!(DateLocale::of_locale("en_GB.UTF-8"), DateLocale::EnDayFirst);
        assert_eq!(DateLocale::of_locale("en-AU"), DateLocale::EnDayFirst);
        assert_eq!(DateLocale::of_locale("de_DE.UTF-8"), DateLocale::De);
        assert_eq!(DateLocale::of_locale("fr_FR@euro"), DateLocale::Fr);
    }

    #[test]
    fn palette_targets_cap_commits_skip_stashes_and_sort_branches() {
        let mut rows: Vec<GraphCommit> = (0..60).map(|i| c(&format!("{i:07}x"), &[])).collect();
        rows.insert(1, stash("st", "0000000x", "stash@{0}"));
        let t = palette_targets(&["zeta".into(), "alpha".into(), "alpha".into()], &rows);
        let labels: Vec<&str> = t.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels[0], "Git: Checkout Branch alpha");
        assert_eq!(labels[1], "Git: Merge Branch alpha");
        assert_eq!(labels[2], "Git: Checkout Branch zeta");
        let commits = t
            .iter()
            .filter(|t| matches!(t.action, PaletteAction::CherryPick(_)))
            .count();
        assert_eq!(
            commits,
            MAX_PALETTE_COMMIT_TARGETS - 1,
            "cap counts the stash row"
        );
        assert!(labels.contains(&"Git: Apply Stash stash@{0} \u{2014} st summary"));
        assert!(labels.contains(&"Git: Pop Stash stash@{0} \u{2014} st summary"));
        assert!(labels.contains(&"Git: Jump to Commit 0000000 \u{2014} 0000000x summary"));
    }

    #[test]
    fn stretched_merge_edges_cross_out_of_child_dot_immediately() {
        // #390 (C:87aa3b6f4): a merge edge's first segment crosses in the
        // first row-height so its stretch runs in the destination lane instead
        // of painting over the trunk in the child's lane.
        let l = assign_layout(
            &[
                c("m", &["p1", "p2"]),
                c("p2", &["base"]),
                c("p1", &["base"]),
                c("base", &[]),
            ],
            Some("m"),
        );
        let g = row_geometry(&l, 4, None);
        let merge_seg = g[0]
            .to_below
            .iter()
            .copied()
            .find(|s| s.merge_edge_first)
            .expect("merge edge first segment on row 0");
        assert_ne!(merge_seg.from_lane, merge_seg.to_lane);
        let first_parent_seg = g[0]
            .to_below
            .iter()
            .copied()
            .find(|s| !s.merge_edge_first)
            .expect("first-parent segment on row 0");
        assert_eq!(first_parent_seg.from_lane, first_parent_seg.to_lane);

        // Under an inline expansion of 120px, the merge edge crosses within [14, 42].
        let stretched = stretched_edge(merge_seg, 28.0, 120.0);
        assert_eq!(
            stretched,
            StretchedEdge::CrossImmediately {
                from_lane: merge_seg.from_lane,
                to_lane: merge_seg.to_lane,
                cross_start_y: 14.0,
                cross_end_y: 42.0,
                end_y: 162.0,
            }
        );

        // A non-merge crossing (f2 joining base) hugs the destination [134, 162].
        let join_seg = Segment {
            from_lane: 1,
            to_lane: 0,
            color: 1,
            merge_edge_first: false,
            dirty: false,
        };
        assert_eq!(
            stretched_edge(join_seg, 28.0, 120.0),
            StretchedEdge::CrossAtDestination {
                from_lane: 1,
                to_lane: 0,
                start_y: 14.0,
                cross_start_y: 134.0,
                end_y: 162.0,
            }
        );
        assert_eq!(
            stretched_edge(first_parent_seg, 28.0, 120.0),
            StretchedEdge::Vertical { lane: 0 }
        );
        assert_eq!(
            stretched_edge(merge_seg, 28.0, 0.0),
            StretchedEdge::Normal {
                from_lane: merge_seg.from_lane,
                to_lane: merge_seg.to_lane,
            }
        );
    }

    #[test]
    fn lineage_trace_follows_first_parent_chain_and_excludes_unrelated_branches() {
        let commits = [
            c("merge_hotfix", &["main2", "hotfix"]),
            c("feature2", &["feature1"]),
            c("hotfix", &["base"]),
            c("feature1", &["base"]),
            c("main2", &["base"]),
            c("base", &[]),
        ];
        let layout = assign_layout(&commits, Some("merge_hotfix"));
        // Tracing feature2 (row 1): includes feature2 (1), feature1 (3), base (5);
        // excludes hotfix (2), main2 (4), merge_hotfix (0).
        let trace = trace_branch_lineage(&commits, &layout, 1);
        assert!(trace.rows.contains(&1));
        assert!(trace.rows.contains(&3));
        assert!(trace.rows.contains(&5));
        assert!(!trace.rows.contains(&2));
        assert!(!trace.rows.contains(&4));
        assert!(!trace.rows.contains(&0));
        assert!(!trace.lit_edges.is_empty());

        // Tracing hotfix (row 2): includes hotfix (2), base (5), and the merge
        // absorption edge from merge_hotfix (row 0) into hotfix (row 2).
        let hotfix_trace = trace_branch_lineage(&commits, &layout, 2);
        assert!(hotfix_trace.rows.contains(&2));
        assert!(hotfix_trace.rows.contains(&5));
        assert!(!hotfix_trace.rows.contains(&1));
        assert!(
            hotfix_trace.segments.iter().any(|s| s.merge_edge),
            "merge edge absorbing hotfix into main stays lit"
        );
    }

    #[test]
    fn branch_status_badges_map_all_statuses_and_omit_unknown() {
        let m = branch_status_badge(Some(BranchStatus::Merged), Some("origin/main")).unwrap();
        assert_eq!(m.label, "merged");
        assert_eq!(m.title, "Merged into origin/main");
        let sq =
            branch_status_badge(Some(BranchStatus::SquashMerged), Some("origin/main")).unwrap();
        assert_eq!(sq.label, "squashed");
        assert_eq!(sq.title, "Squash-merged into origin/main");
        let st = branch_status_badge(Some(BranchStatus::Stale), None).unwrap();
        assert_eq!(st.label, "stale");
        assert!(st.title.contains("Behind its tracking counterpart"));
        assert_eq!(
            branch_status_badge(Some(BranchStatus::Unknown), Some("main")),
            None
        );
        assert_eq!(branch_status_badge(None, Some("main")), None);
    }

    #[test]
    fn base_update_merges_detects_only_pr_base_syncs_and_prefers_remote_base() {
        let commits = [
            c("pr_sync", &["pr_work", "remote_main"]),
            c("pr_work", &["pr_unrelated"]),
            c("pr_unrelated", &["base", "side"]),
            c("side", &["base"]),
            c("remote_main", &["local_main"]),
            c("local_main", &["base"]),
            c("base", &[]),
        ];
        let mut decs: HashMap<String, Vec<RefDecoration>> = HashMap::new();
        decs.insert("pr_sync".into(), vec![d(RefKind::LocalBranch, "feature")]);
        decs.insert(
            "remote_main".into(),
            vec![d(RefKind::RemoteBranch, "origin/main")],
        );
        decs.insert("local_main".into(), vec![d(RefKind::LocalBranch, "main")]);
        let prs = [OpenPrBase {
            number: 27,
            head_ref: "feature".into(),
            base_ref: "main".into(),
            base_remote: Some("origin".into()),
        }];
        let muted = base_update_merge_oids(&commits, &decs, &prs);
        assert!(muted.contains("pr_sync"));
        assert!(!muted.contains("pr_unrelated"));
        assert!(should_mute_base_update_merge("pr_sync", &muted, true));
        assert!(!should_mute_base_update_merge("pr_sync", &muted, false));
        assert!(!should_mute_base_update_merge("pr_unrelated", &muted, true));
    }

    #[test]
    fn author_filter_and_exact_branch_refs() {
        let branches = [
            entry("main", false),
            entry("experiment", false),
            entry("origin/legacy-import", true),
        ];
        assert_eq!(branch_ref(&branches[0]), "refs/heads/main");
        assert_eq!(
            branch_ref(&branches[2]),
            "refs/remotes/origin/legacy-import"
        );
        let authors: HashMap<String, String> = [
            ("main".into(), "Alice".into()),
            ("experiment".into(), "Bob".into()),
            ("origin/legacy-import".into(), "Bob".into()),
        ]
        .into_iter()
        .collect();
        assert_eq!(author_options(&authors), ["Alice", "Bob"]);
        let hidden = HashSet::new();
        let bob = branches_by_author(&branches, &authors, "Bob", &hidden);
        assert_eq!(bob, ["experiment", "origin/legacy-import"]);
        let all: Vec<String> = branches.iter().map(|b| b.name.clone()).collect();
        // Start from none selected -> ticking Bob selects exactly Bob's branches.
        let sel = toggle_author_in_filter(Some(&[]), &all, &bob).unwrap();
        assert_eq!(sel, ["experiment", "origin/legacy-import"]);
        assert!(is_author_shown(&bob, Some(&sel), &hidden));
        // Unticking Bob deselects them.
        let empty = toggle_author_in_filter(Some(&sel), &all, &bob).unwrap();
        assert!(empty.is_empty());
        // With origin/legacy-import hidden as remote-only, Bob governs only experiment.
        let hidden_set: HashSet<String> = ["origin/legacy-import".into()].into_iter().collect();
        assert_eq!(
            branches_by_author(&branches, &authors, "Bob", &hidden_set),
            ["experiment"]
        );
    }

    #[test]
    fn column_table_width_and_viewport_anchor_movement() {
        let full = GraphColumnWidths {
            graph: 56.0,
            author: Some(120.0),
            date: Some(84.0),
            commit: true,
            parent: true,
        };
        let min_w = minimum_graph_table_width(&full);
        assert_eq!(
            min_w,
            56.0 + 20.0 + 14.0 + 160.0 + 128.0 + 92.0 + 76.0 + 136.0
        );
        let no_parent = GraphColumnWidths {
            parent: false,
            ..full
        };
        assert_eq!(
            minimum_graph_table_width(&no_parent),
            min_w - (PARENT_COL_WIDTH + 16.0)
        );
        assert_eq!(auto_graph_width(1, 14.0), 28.0);
        assert_eq!(auto_graph_width(4, 14.0), 56.0);
        let a = GraphViewportPosition {
            top: 100.0,
            left: 0.0,
        };
        assert!(!graph_viewport_moved(a, a));
        assert!(graph_viewport_moved(
            a,
            GraphViewportPosition {
                top: 76.0,
                left: 0.0
            }
        ));
        assert!(graph_viewport_moved(
            a,
            GraphViewportPosition {
                top: 100.0,
                left: 20.0
            }
        ));
    }

    #[test]
    fn dates_localise_month_names_outside_english() {
        let now_ms = 1_764_936_000_000; // 2025-12-05
        let nov_17 = 1_763_337_600; // 2025-11-17
        let mar_15 = 1_742_000_000; // 2025-03-15
        assert_eq!(
            format_graph_date_locale(nov_17, now_ms, DateLocale::of_locale("fr_FR.UTF-8")),
            "17 nov. 2025"
        );
        assert_eq!(
            format_graph_date_locale(mar_15, now_ms, DateLocale::of_locale("de_DE.UTF-8")),
            "15. M\u{00e4}rz 2025"
        );
        assert_eq!(
            format_graph_date_locale(nov_17, now_ms, DateLocale::of_locale("ja_JP.UTF-8")),
            "2025\u{5e74}11\u{6708}17\u{65e5}"
        );
        assert_eq!(
            format_graph_date_locale(nov_17, now_ms, DateLocale::of_locale("ko_KR.UTF-8")),
            "2025\u{b144} 11\u{c6d4} 17\u{c77c}"
        );
        assert_eq!(
            format_graph_date_locale(nov_17, now_ms, DateLocale::of_locale("es_ES.UTF-8")),
            "17 nov 2025"
        );
        assert_eq!(
            format_graph_date_locale(nov_17, now_ms, DateLocale::of_locale("pt_BR.UTF-8")),
            "17 de nov. de 2025"
        );
        assert_eq!(
            format_graph_date_locale(nov_17, now_ms, DateLocale::of_locale("ru_RU.UTF-8")),
            "17 \u{043d}\u{043e}\u{044f}\u{0431}. 2025"
        );
    }

    #[test]
    fn base_update_merge_oids_matches_slashless_remote_ref_fallback() {
        // Matches TS `ref.name.slice(ref.name.indexOf("/") + 1) === branch`:
        // when a remote ref has no '/', indexOf('/') == -1 so the full name matches.
        let commits = vec![
            c("m", &["f", "b"]),
            c("f", &["a"]),
            c("b", &["a"]),
            c("a", &[]),
        ];
        let mut decs = HashMap::new();
        decs.insert(
            "m".into(),
            vec![RefDecoration {
                kind: RefKind::LocalBranch,
                name: "feat".into(),
            }],
        );
        decs.insert(
            "b".into(),
            vec![RefDecoration {
                kind: RefKind::RemoteBranch,
                name: "main".into(),
            }],
        );
        let prs = vec![OpenPrBase {
            number: 7,
            head_ref: "feat".into(),
            base_ref: "main".into(),
            base_remote: None,
        }];
        let muted = base_update_merge_oids(&commits, &decs, &prs);
        assert!(muted.contains("m"));
    }

    #[test]
    fn row_text_opacity_and_row_trace_state_match_presentation_rules() {
        let normal = c("n", &["p1"]);
        let merge = c("m", &["p1", "p2"]);
        let base_upd: HashSet<String> = ["m".to_string()].into_iter().collect();

        assert_eq!(row_text_opacity(&normal, &base_upd, true, true), 1.0);
        assert_eq!(row_text_opacity(&merge, &base_upd, true, true), 0.32);
        assert_eq!(row_text_opacity(&merge, &base_upd, false, true), 0.32);
        assert_eq!(row_text_opacity(&merge, &base_upd, true, false), 0.5);
        assert_eq!(row_text_opacity(&merge, &base_upd, false, false), 1.0);

        let commits = vec![c("f", &["a"]), c("b", &["a"]), c("a", &[])];
        let layout = assign_layout(&commits, None);
        let trace = trace_branch_lineage(&commits, &layout, 0);
        assert_eq!(row_trace_state(0, None), None);
        assert_eq!(row_trace_state(0, Some(&trace)), Some(RowTraceState::Lit));
        assert_eq!(row_trace_state(1, Some(&trace)), Some(RowTraceState::Dim));
        assert_eq!(row_trace_state(2, Some(&trace)), Some(RowTraceState::Lit));
    }
}

#[cfg(test)]
mod lane_centre_tests {
    use super::lane_centre_x;

    #[test]
    fn lane_centres_follow_the_scaled_svg_without_rounding() {
        // WebView `x = lane * 14 + 7` inside a clip at left: 10px, zoomed.
        assert_eq!(lane_centre_x(0, 14., 1.0), 17.);
        assert_eq!(lane_centre_x(3, 14., 1.0), 59.);
        // 140%: lane pitch 19.6, not 20.
        assert!((lane_centre_x(0, 14., 1.4) - 23.8).abs() < 1e-4);
        assert!((lane_centre_x(3, 14., 1.4) - 82.6).abs() < 1e-4);
        let pitch = lane_centre_x(4, 14., 1.4) - lane_centre_x(3, 14., 1.4);
        assert!((pitch - 19.6).abs() < 1e-4);
    }
}
