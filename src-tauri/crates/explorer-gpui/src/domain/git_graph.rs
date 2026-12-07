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
}

/// What one virtualized row draws: the line halves entering it from above and
/// leaving it downwards. Lines advance exactly one row per point, so every
/// line is the union of these halves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowGeometry {
    pub from_above: Vec<Segment>,
    pub to_below: Vec<Segment>,
}

/// Per-row geometry for `layout` over `rows` rows.
pub fn row_geometry(layout: &GraphLayout, rows: usize) -> Vec<RowGeometry> {
    let mut out = vec![RowGeometry::default(); rows];
    for line in &layout.branches {
        for pair in line.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let seg = Segment {
                from_lane: a.lane,
                to_lane: b.lane,
                color: line.color,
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

/// Reference-default 12-colour palette (RGB).
pub const GRAPH_PALETTE: [u32; 12] = [
    0x0085d9, 0xd9008f, 0x00d90a, 0xd98500, 0xa300d9, 0xff0000, 0x00d9cc, 0xe138e8, 0x85d900,
    0xdc5b23, 0x6f24d6, 0xffcc00,
];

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

/// How `Intl.DateTimeFormat(undefined, { year, month: "short", day })`
/// orders a date in the system locale: "Nov 17, 2026" in US English (and
/// the C locale, which browsers read as en-US), "17 Nov 2026" in the
/// day-first English locales (en-AU, en-GB, ...), where CLDR also spells
/// September "Sept".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
    MonthFirst,
    DayFirst,
}

impl DateStyle {
    /// The style of POSIX locale `name` (`en_AU.UTF-8`, `en-US`, `C`).
    /// Month-first for US English, the C/POSIX locale and an unset one;
    /// day-first otherwise (the date order every other locale uses for a
    /// short month; their month names are not localised here).
    pub fn of_locale(name: &str) -> DateStyle {
        let tag = name
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .replace('-', "_")
            .to_ascii_lowercase();
        match tag.as_str() {
            "" | "c" | "posix" | "en" | "en_us" | "en_ca" | "en_ph" | "en_um" | "en_as"
            | "en_gu" | "en_pr" | "en_vi" => DateStyle::MonthFirst,
            _ => DateStyle::DayFirst,
        }
    }

    /// The process's UI language as WebKitGTK reads it
    /// (`g_get_language_names`: the first of `LANGUAGE`, `LC_ALL`,
    /// `LC_MESSAGES`, `LANG`), read once. Windows and macOS read their
    /// region from the system, which this shell does not yet: there an
    /// unset environment gives the US order.
    pub fn from_env() -> DateStyle {
        static STYLE: std::sync::OnceLock<DateStyle> = std::sync::OnceLock::new();
        *STYLE.get_or_init(|| {
            let read = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
            let pick = read("LANGUAGE")
                .map(|v| v.split(':').next().unwrap_or("").to_string())
                .or_else(|| read("LC_ALL"))
                .or_else(|| read("LC_MESSAGES"))
                .or_else(|| read("LANG"))
                .unwrap_or_default();
            DateStyle::of_locale(&pick)
        })
    }
}

/// `formatGraphDate`: commits from the same day read as an age ("5m",
/// #389, #458); older ones as the locale's short date, "Dec 5, 2026" or
/// "5 Dec 2026". Days are UTC days here (the crate has no time-zone
/// database).
pub fn format_graph_date(unix_seconds: i64, now_ms: i64, style: DateStyle) -> String {
    let day = unix_seconds.div_euclid(86_400);
    let today = now_ms.div_euclid(1000).div_euclid(86_400);
    if day == today {
        return compact_relative_time(now_ms - unix_seconds * 1000);
    }
    let (y, m, d) = civil_from_days(day);
    match style {
        DateStyle::MonthFirst => format!("{} {d}, {y}", MONTHS[(m - 1) as usize]),
        DateStyle::DayFirst => {
            let month = if m == 9 {
                "Sept"
            } else {
                MONTHS[(m - 1) as usize]
            };
            format!("{d} {month} {y}")
        }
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
        let g = row_geometry(&l, commits.len());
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
        let g = row_geometry(&l, 4);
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
        let us = DateStyle::MonthFirst;
        assert_eq!(format_graph_date(1_764_936_000 - 300, now_ms, us), "5m");
        assert_eq!(
            format_graph_date(1_764_936_000 - 86_400, now_ms, us),
            "Dec 4, 2025"
        );
        assert_eq!(format_graph_date(0, now_ms, us), "Jan 1, 1970");
        assert_eq!(format_graph_date(951_782_400, now_ms, us), "Feb 29, 2000");
    }

    /// The parity report: the WebView under en_AU wrote "17 Nov 2026"
    /// where GPUI wrote "Nov 17, 2026" (`Intl.DateTimeFormat(undefined)`
    /// follows the system locale).
    #[test]
    fn dates_follow_the_locales_order() {
        let now_ms = 1_764_936_000_000;
        let au = DateStyle::of_locale("en_AU.UTF-8");
        assert_eq!(au, DateStyle::DayFirst);
        assert_eq!(format_graph_date(1_763_337_600, now_ms, au), "17 Nov 2025");
        assert_eq!(format_graph_date(1_757_000_000, now_ms, au), "4 Sept 2025");
        assert_eq!(format_graph_date(1_764_936_000 - 300, now_ms, au), "5m");
        for us in [
            "en_US.UTF-8",
            "en-US",
            "en_CA.UTF-8",
            "C",
            "POSIX",
            "C.UTF-8",
            "",
        ] {
            assert_eq!(DateStyle::of_locale(us), DateStyle::MonthFirst, "{us:?}");
        }
        for day_first in ["en_GB.UTF-8", "de_DE.UTF-8", "fr_FR@euro", "en-AU"] {
            assert_eq!(
                DateStyle::of_locale(day_first),
                DateStyle::DayFirst,
                "{day_first:?}"
            );
        }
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
}
