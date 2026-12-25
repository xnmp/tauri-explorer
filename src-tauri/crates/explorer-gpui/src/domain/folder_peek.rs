//! Folder Peek (#1238): folders expand in place. Pure membership, tree
//! flattening and gesture policy, ported from `domain/folder-peek.ts`,
//! `folder-peek-flat.ts`, `folder-peek-memory.ts` and `peek-filter.ts`.
//!
//! The expanded set is session-only and per pane. The tree it opens is a
//! flat list of rows: entries (with depth and parent) and the
//! Loading/Empty/Error status rows of open peeks, which are never
//! selectable.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::domain::entry_lineage::{occurrence_key, GroupedLineage};
use crate::domain::navigation::ViewMode;
use crate::domain::paths;

/// Remembered expansions per pane (`toggleExpanded`'s cap).
pub const EXPANDED_CAP: usize = 500;
/// Open peeks whose folders are watched (`choosePeekWatches`).
pub const PEEK_WATCH_CAP: usize = 16;
/// A slow peek listing shows "Loading…" only after this long (#1509), and
/// so does a pane reading its next folder (`FileList.svelte`).
pub const LOADING_DELAY: Duration = Duration::from_millis(150);
/// A pane drawn from its folder cache keeps that listing while the read
/// reconciles it, and shows "Loading..." only once the read counts as
/// stuck: the WebView's `SLOW_LOAD_THRESHOLD_MS` (`load-diagnostics.ts`).
/// A slow but live read never flashes the spinner over a revisit.
pub const STUCK_LOAD: Duration = Duration::from_secs(5);
/// The caret-less double-click notice repeats at most this often (#1307).
pub const NOTICE_COOLDOWN: Duration = Duration::from_secs(60);
/// Levels below a top-level folder the filter searches (#1510).
pub const FILTER_MAX_DEPTH: usize = 3;
/// Directory listings one filter scan may read.
pub const FILTER_MAX_DIRECTORIES: usize = 2_000;
/// Entries those listings may hold in total.
pub const FILTER_MAX_ENTRIES: usize = 50_000;

/// Details indent per depth (`--peek-indent`), List per depth.
pub const DETAILS_INDENT: f32 = 22.0;
pub const LIST_INDENT: f32 = 16.0;

/// The user's open folders, each with the ordinal of its opening (newer is
/// larger). Ordinals decide watch priority and eviction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExpandedPaths {
    paths: HashMap<String, u64>,
    next: u64,
}

impl ExpandedPaths {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains_key(path)
    }

    pub fn ordinal(&self, path: &str) -> Option<u64> {
        self.paths.get(path).copied()
    }

    /// These open folders plus `temporary` ones (spring-loaded peeks, #1242),
    /// which take ordinal 0: they never outrank a user peek for a watch, and
    /// are never remembered as the user's.
    pub fn with_temporary(&self, temporary: &[String]) -> std::borrow::Cow<'_, Self> {
        if temporary.iter().all(|p| self.contains(p)) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut all = self.clone();
        for path in temporary {
            all.paths.entry(path.clone()).or_insert(0);
        }
        std::borrow::Cow::Owned(all)
    }

    /// Paths in opening order.
    pub fn paths(&self) -> Vec<String> {
        let mut all: Vec<(&String, &u64)> = self.paths.iter().collect();
        all.sort_by_key(|(_, o)| **o);
        all.into_iter().map(|(p, _)| p.clone()).collect()
    }

    /// Opens `path`, or closes it when open. Returns whether it is now open.
    /// Past [`EXPANDED_CAP`] the oldest opening is forgotten.
    pub fn toggle(&mut self, path: &str) -> bool {
        if self.paths.remove(path).is_some() {
            return false;
        }
        self.next += 1;
        self.paths.insert(path.to_string(), self.next);
        if self.paths.len() > EXPANDED_CAP {
            if let Some(oldest) = self
                .paths
                .iter()
                .min_by_key(|(_, o)| **o)
                .map(|(p, _)| p.clone())
            {
                self.paths.remove(&oldest);
            }
        }
        true
    }

    pub fn open(&mut self, path: &str) {
        if !self.contains(path) {
            self.toggle(path);
        }
    }

    pub fn clear(&mut self) {
        self.paths.clear();
    }

    /// `pruneExpanded`: a complete listing of `parent` proves which of its
    /// subfolders still exist. An open path below `parent` stays only while
    /// the child of `parent` on its way is a listed folder.
    pub fn prune(&mut self, parent: &str, listed_dirs: &HashSet<String>) {
        if !self
            .paths
            .keys()
            .any(|p| p != parent && paths::is_within(p, parent))
        {
            return;
        }
        self.paths.retain(|key, _| {
            // A lineage occurrence key leads with the path it hangs from.
            let path = key
                .split(crate::domain::entry_lineage::OCCURRENCE_SEPARATOR)
                .next()
                .unwrap_or(key);
            if path == parent || !paths::is_within(path, parent) {
                return true;
            }
            let mut child = path.to_string();
            loop {
                match paths::parent(&child) {
                    Some(up) if up == parent || up == parent.trim_end_matches('/') => break,
                    Some(up) if up.len() < child.len() => child = up,
                    _ => return false,
                }
            }
            listed_dirs.contains(&child)
        });
    }
}

/// Up to `cap` of the `reachable` open folders to watch, most recently
/// opened first (`choosePeekWatches`).
pub fn choose_peek_watches(
    reachable: &[String],
    expanded: &ExpandedPaths,
    cap: usize,
) -> Vec<String> {
    let mut sorted: Vec<&String> = reachable.iter().collect();
    sorted.sort_by_key(|p| std::cmp::Reverse(expanded.ordinal(p).unwrap_or(0)));
    sorted.into_iter().take(cap).cloned().collect()
}

/// Whether a pane may peek (`peekCapability`): Details and List nest freely;
/// Tiles panels open top-level folders only (#1241). Off, or a virtual
/// location such as the Recycle Bin, is "none": no carets, flat entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeekCapability {
    None,
    Tree,
    TopLevel,
}

pub fn peek_capability(enabled: bool, plain_location: bool, view: ViewMode) -> PeekCapability {
    if !enabled || !plain_location {
        return PeekCapability::None;
    }
    match view {
        ViewMode::Details | ViewMode::List => PeekCapability::Tree,
        ViewMode::Tiles => PeekCapability::TopLevel,
    }
}

/// `canPeekAt`: a Tiles panel's subfolder is a leaf, like a file.
pub fn can_peek_at(capability: PeekCapability, depth: usize) -> bool {
    match capability {
        PeekCapability::Tree => true,
        PeekCapability::TopLevel => depth == 0,
        PeekCapability::None => false,
    }
}

/// A folder row's pointer policy (`rowClickOwnsPeek`): with carets hidden a
/// plain click toggles its peek, so a double-click (two toggles) does not
/// also navigate; Open (Enter) is the way in (#1298).
pub fn row_click_owns_peek(carets_shown: bool, is_dir: bool, eligible: bool) -> bool {
    !carets_shown && is_dir && eligible
}

/// `shouldToggleOnRowClick`: modifier clicks and drag ends stay selection
/// gestures.
pub fn should_toggle_on_row_click(
    carets_shown: bool,
    is_dir: bool,
    eligible: bool,
    any_modifier: bool,
    was_drag: bool,
) -> bool {
    row_click_owns_peek(carets_shown, is_dir, eligible) && !was_drag && !any_modifier
}

/// The toast a refused folder double-click shows; `open_shortcut` is the
/// Open command's current binding, `None` when unbound.
pub fn caretless_double_click_notice(open_shortcut: Option<&str>) -> String {
    let how = match open_shortcut {
        Some(key) => format!("Use {key}"),
        None => "Use Open in the context menu".to_string(),
    };
    format!("Double-click is disabled while peek carets are off. {how} to navigate into folders.")
}

/// Window-wide rate limit for the caret-less notice: suppressed gestures do
/// not postpone the next reminder (#1307).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoticeCooldown {
    last: Option<Instant>,
}

impl NoticeCooldown {
    /// Whether to show the notice now; records the showing.
    pub fn admit(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < NOTICE_COOLDOWN)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// What Peek into Folder toggles (`resolvePeekCommandTarget`): the cursor's
/// folder when it can peek, else the peek holding the cursor (closing it).
pub fn resolve_peek_command_target(
    capability: PeekCapability,
    cursor: Option<&TreePlace>,
) -> Option<String> {
    let place = cursor?;
    if capability == PeekCapability::None {
        return None;
    }
    if place.is_dir && can_peek_at(capability, place.depth) {
        return Some(place.path.clone());
    }
    (place.depth > 0).then(|| place.parent.clone())
}

/// The peek Escape closes (`resolvePeekEscape`): the one holding the cursor.
pub fn resolve_peek_escape(cursor: Option<&TreePlace>) -> Option<String> {
    let place = cursor?;
    (place.depth > 0).then(|| place.parent.clone())
}

/// An entry's place in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreePlace {
    pub path: String,
    pub parent: String,
    pub depth: usize,
    pub is_dir: bool,
}

/// Operation roots of a selection: a path inside another selected folder is
/// covered by it (a drag of a folder and its peeked child moves the folder).
pub fn operation_roots(selected: &[String]) -> Vec<String> {
    // Component order puts a folder right before its descendants, so one
    // pass against the last kept root finds the covered paths: O(n log n).
    let mut order: Vec<usize> = (0..selected.len()).collect();
    order.sort_by(|&a, &b| selected[a].split('/').cmp(selected[b].split('/')));
    let mut covered = vec![false; selected.len()];
    let mut root: Option<&str> = None;
    for i in order {
        let path = selected[i].as_str();
        match root {
            Some(r) if r != path && paths::is_within(path, r) => covered[i] = true,
            _ => root = Some(path),
        }
    }
    selected
        .iter()
        .zip(covered)
        .filter(|(_, c)| !c)
        .map(|(p, _)| p.clone())
        .collect()
}

/// Why Compress refuses a selection (`archiveRoots`).
pub const SAME_NAME_ARCHIVE: &str = "Selected items have the same name";

/// `archiveRoots`: a ZIP names each member by its basename alone, so two
/// operation roots with one name (children of different peeked folders)
/// would collide inside the archive. Names compare case-insensitively when
/// `fold_case` (Windows). The roots, or why they are refused.
pub fn archive_roots(roots: Vec<String>, fold_case: bool) -> Result<Vec<String>, &'static str> {
    let mut names = HashSet::new();
    for root in &roots {
        let name = paths::basename(root);
        let name = if fold_case {
            name.to_lowercase()
        } else {
            name.to_string()
        };
        if !names.insert(name) {
            return Err(SAME_NAME_ARCHIVE);
        }
    }
    Ok(roots)
}

/// One child of a folder level, already projected (sorted, hidden rule).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Child<I> {
    pub item: I,
    pub path: String,
    pub is_dir: bool,
}

/// A peek folder's listing as the tree sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level<I> {
    Loaded(Vec<Child<I>>),
    /// Requested; `show` once [`LOADING_DELAY`] has passed.
    Loading {
        show: bool,
    },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeekRow<I> {
    Entry {
        item: I,
        path: String,
        /// Row occurrence key: `path` at depth 0 and inside folder peeks, or
        /// `<parent_key>\0<path>` beneath a lineage parent/group (#1431).
        key: String,
        parent: String,
        is_dir: bool,
        depth: usize,
        /// Whether this row can open a peek (folder or lineage parent).
        can_peek: bool,
        /// An open folder or lineage parent (its peek's rows follow).
        expanded: bool,
        /// Directly under a lineage parent or lineage group (#1449).
        lineage_child: bool,
        entry: usize,
        /// 1-based position among its siblings, and their count
        /// (`aria-posinset`/`aria-setsize`).
        set: (usize, usize),
    },
    /// A multi-parent lineage co-parent group row ("with B", #1431).
    LineageGroup {
        id: String,
        key: String,
        parent: String,
        depth: usize,
        expanded: bool,
        label: String,
        thumbnail_path: Option<String>,
        /// The other parents the group's files are made from (`S \ P`).
        co_parents: Vec<crate::domain::entry_lineage::LineageCoParent>,
        count: usize,
    },
    /// Loading / Empty / Error / No matching items: not selectable.
    State {
        parent: String,
        depth: usize,
        message: String,
    },
}

impl<I> PeekRow<I> {
    pub fn depth(&self) -> usize {
        match self {
            PeekRow::Entry { depth, .. }
            | PeekRow::LineageGroup { depth, .. }
            | PeekRow::State { depth, .. } => *depth,
        }
    }
}

/// An open folder's rows: `[start_row, end_row)` follow its own row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekGroup {
    pub path: String,
    pub depth: usize,
    pub start_row: usize,
    pub end_row: usize,
}

/// How far a tree's line goes in one row: on down to the next, or no further
/// than the row, its group's last child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchEnd {
    Below,
    Here,
}

/// The lines that cross row `row` of `rows`, one for each open group that has
/// a child at or under it: the group folder's depth, and where the line ends.
pub fn branches<I>(rows: &PeekRows<I>, row: usize) -> Vec<(usize, BranchEnd)> {
    rows.groups
        .iter()
        .filter(|g| g.start_row <= row && row < g.end_row)
        .filter_map(|g| {
            let last = (g.start_row..g.end_row.min(rows.rows.len()))
                .rev()
                .find(|i| rows.rows[*i].depth() == g.depth + 1)?;
            match row.cmp(&last) {
                std::cmp::Ordering::Less => Some((g.depth, BranchEnd::Below)),
                std::cmp::Ordering::Equal => Some((g.depth, BranchEnd::Here)),
                std::cmp::Ordering::Greater => None,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekRows<I> {
    pub rows: Vec<PeekRow<I>>,
    /// Entry index → row index.
    pub entry_rows: Vec<usize>,
    pub groups: Vec<PeekGroup>,
    /// Open folders whose peeks are reachable (listed and loaded or loading).
    pub open: Vec<String>,
}

impl<I> PeekRows<I> {
    pub fn entry_count(&self) -> usize {
        self.entry_rows.len()
    }
}

/// `flattenPeekEntries` + `buildPeekRows`: the root's children, with every
/// reachable open folder's level inserted after it. `level` answers a
/// folder's projected listing (`None`: not requested yet). `filtered`: the
/// pane filter is on, so a childless peek reads "No matching items" (#1510).
/// `lineage` groups the root's rows under their parents (#1431).
pub fn flatten<I: Clone>(
    root: &str,
    root_children: Vec<Child<I>>,
    expanded: &ExpandedPaths,
    capability: PeekCapability,
    filtered: bool,
    lineage: Option<&GroupedLineage>,
    mut level: impl FnMut(&str) -> Option<Level<I>>,
) -> PeekRows<I> {
    let mut rows: Vec<PeekRow<I>> = Vec::with_capacity(root_children.len());
    let mut entry_rows = Vec::with_capacity(root_children.len());
    let mut groups: Vec<PeekGroup> = Vec::new();
    let mut open = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    enum FrameItem<I> {
        Entry {
            child: Child<I>,
            key: String,
            lineage_child: bool,
        },
        Group {
            id: String,
            key: String,
            label: String,
            thumbnail_path: Option<String>,
            co_parents: Vec<crate::domain::entry_lineage::LineageCoParent>,
            members: Vec<usize>,
        },
    }

    struct Frame<I> {
        items: std::vec::IntoIter<FrameItem<I>>,
        parent: String,
        depth: usize,
        group: Option<usize>,
        size: usize,
        emitted: usize,
    }

    let initial: Vec<FrameItem<I>> = match lineage {
        Some(grouped) => grouped
            .roots
            .iter()
            .filter_map(|&idx| root_children.get(idx).cloned())
            .map(|child| {
                let key = child.path.clone();
                FrameItem::Entry {
                    child,
                    key,
                    lineage_child: false,
                }
            })
            .collect(),
        None => root_children
            .iter()
            .cloned()
            .map(|child| {
                let key = child.path.clone();
                FrameItem::Entry {
                    child,
                    key,
                    lineage_child: false,
                }
            })
            .collect(),
    };

    let mut stack = vec![Frame {
        size: initial.len(),
        emitted: 0,
        items: initial.into_iter(),
        parent: root.to_string(),
        depth: 0,
        group: None,
    }];

    while let Some(frame) = stack.last_mut() {
        let Some(item) = frame.items.next() else {
            let done = stack.pop().expect("non-empty");
            if let Some(g) = done.group {
                groups[g].end_row = rows.len();
            }
            continue;
        };
        let depth = frame.depth;
        let parent = frame.parent.clone();
        match item {
            FrameItem::Group {
                id,
                key,
                label,
                thumbnail_path,
                co_parents,
                members,
            } => {
                if !seen.insert(key.clone()) {
                    continue;
                }
                let is_open = can_peek_at(capability, depth)
                    && (expanded.contains(&key) || expanded.contains(&id));
                let count = members.len();
                rows.push(PeekRow::LineageGroup {
                    id: id.clone(),
                    key: key.clone(),
                    parent,
                    depth,
                    expanded: is_open,
                    label,
                    thumbnail_path,
                    co_parents,
                    count,
                });
                if !is_open {
                    continue;
                }
                let group = groups.len();
                groups.push(PeekGroup {
                    path: key.clone(),
                    depth,
                    start_row: rows.len(),
                    end_row: rows.len(),
                });
                let member_items: Vec<FrameItem<I>> = members
                    .into_iter()
                    .filter_map(|idx| root_children.get(idx).cloned())
                    .map(|child| {
                        let child_key = occurrence_key(&key, &child.path);
                        FrameItem::Entry {
                            child,
                            key: child_key,
                            lineage_child: true,
                        }
                    })
                    .collect();
                stack.push(Frame {
                    size: member_items.len(),
                    emitted: 0,
                    items: member_items.into_iter(),
                    parent: root.to_string(),
                    depth: depth + 1,
                    group: Some(group),
                });
            }
            FrameItem::Entry {
                child,
                key,
                lineage_child,
            } => {
                if !seen.insert(key.clone()) {
                    continue;
                }
                frame.emitted += 1;
                let set = (frame.emitted, frame.size);
                let lineage_kids = if !child.is_dir {
                    lineage.and_then(|g| g.children(&child.path))
                } else {
                    None
                };
                let can_peek =
                    can_peek_at(capability, depth) && (child.is_dir || lineage_kids.is_some());
                let is_open = can_peek
                    && (expanded.contains(&key) || (depth == 0 && expanded.contains(&child.path)));
                entry_rows.push(rows.len());
                rows.push(PeekRow::Entry {
                    item: child.item,
                    path: child.path.clone(),
                    key: key.clone(),
                    parent,
                    is_dir: child.is_dir,
                    depth,
                    can_peek,
                    expanded: is_open,
                    lineage_child,
                    entry: entry_rows.len() - 1,
                    set,
                });
                if !is_open {
                    continue;
                }
                if let Some(kids) = lineage_kids {
                    let group = groups.len();
                    groups.push(PeekGroup {
                        path: key.clone(),
                        depth,
                        start_row: rows.len(),
                        end_row: rows.len(),
                    });
                    let mut child_items = Vec::with_capacity(kids.groups.len() + kids.direct.len());
                    for g in &kids.groups {
                        child_items.push(FrameItem::Group {
                            id: g.id.clone(),
                            key: occurrence_key(&key, &g.id),
                            label: g.label.clone(),
                            thumbnail_path: g.thumbnail_path.clone(),
                            co_parents: g.co_parents.clone(),
                            members: g.members.clone(),
                        });
                    }
                    for &idx in &kids.direct {
                        if let Some(member) = root_children.get(idx).cloned() {
                            let child_key = occurrence_key(&key, &member.path);
                            child_items.push(FrameItem::Entry {
                                child: member,
                                key: child_key,
                                lineage_child: true,
                            });
                        }
                    }
                    stack.push(Frame {
                        size: child_items.len(),
                        emitted: 0,
                        items: child_items.into_iter(),
                        parent: root.to_string(),
                        depth: depth + 1,
                        group: Some(group),
                    });
                    continue;
                }
                open.push(child.path.clone());
                let group = groups.len();
                groups.push(PeekGroup {
                    path: child.path.clone(),
                    depth,
                    start_row: rows.len(),
                    end_row: rows.len(),
                });
                let state = |message: String| PeekRow::State {
                    parent: child.path.clone(),
                    depth: depth + 1,
                    message,
                };
                match level(&child.path) {
                    None | Some(Level::Loading { show: false }) => {
                        groups[group].end_row = rows.len()
                    }
                    Some(Level::Loading { show: true }) => {
                        rows.push(state("Loading\u{2026}".into()));
                        groups[group].end_row = rows.len();
                    }
                    Some(Level::Error(e)) => {
                        rows.push(state(format!("Can't open folder: {e}")));
                        groups[group].end_row = rows.len();
                    }
                    Some(Level::Loaded(children)) if children.is_empty() => {
                        rows.push(state(
                            if filtered {
                                "No matching items"
                            } else {
                                "Empty folder"
                            }
                            .into(),
                        ));
                        groups[group].end_row = rows.len();
                    }
                    Some(Level::Loaded(children)) => {
                        let items: Vec<FrameItem<I>> = children
                            .into_iter()
                            .map(|c| {
                                let k = c.path.clone();
                                FrameItem::Entry {
                                    child: c,
                                    key: k,
                                    lineage_child: false,
                                }
                            })
                            .collect();
                        stack.push(Frame {
                            size: items.len(),
                            emitted: 0,
                            items: items.into_iter(),
                            parent: child.path.clone(),
                            depth: depth + 1,
                            group: Some(group),
                        });
                    }
                }
            }
        }
    }
    PeekRows {
        rows,
        entry_rows,
        groups,
        open,
    }
}

/// One directory entry as the filter scan reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanEntry {
    pub path: String,
    pub name_lower: String,
    pub is_dir: bool,
    pub hidden: bool,
}

/// `peekFilterKeeps`: folders with a name match at most `max_depth` levels
/// below a top-level folder (each nested folder one level fewer). Unknown
/// listings prove nothing. `listing` answers the scan's cache.
pub fn filter_keeps<'a>(
    top: impl IntoIterator<Item = (&'a str, bool)>,
    listing: &dyn Fn(&str) -> Option<&'a [ScanEntry]>,
    query: &str,
    show_hidden: bool,
    max_depth: usize,
) -> HashSet<String> {
    let needle = query.trim().to_lowercase();
    let mut keeps = HashSet::new();
    if needle.is_empty() {
        return keeps;
    }
    let mut visited = HashSet::new();
    fn reaches<'a>(
        dir: &str,
        budget: usize,
        needle: &str,
        show_hidden: bool,
        listing: &dyn Fn(&str) -> Option<&'a [ScanEntry]>,
        keeps: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> bool {
        if budget == 0 || !visited.insert(dir.to_string()) {
            return false;
        }
        let Some(children) = listing(dir) else {
            return false;
        };
        let mut found = false;
        for child in children.iter().filter(|c| show_hidden || !c.hidden) {
            if child.name_lower.contains(needle) {
                found = true;
            }
            if child.is_dir
                && reaches(
                    &child.path,
                    budget - 1,
                    needle,
                    show_hidden,
                    listing,
                    keeps,
                    visited,
                )
            {
                keeps.insert(child.path.clone());
                found = true;
            }
        }
        found
    }
    for (path, is_dir) in top {
        if is_dir
            && reaches(
                path,
                max_depth,
                &needle,
                show_hidden,
                listing,
                &mut keeps,
                &mut visited,
            )
        {
            keeps.insert(path.to_string());
        }
    }
    keeps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child(path: &str, is_dir: bool) -> Child<()> {
        Child {
            item: (),
            path: path.into(),
            is_dir,
        }
    }

    fn entry_paths(rows: &PeekRows<()>) -> Vec<String> {
        rows.rows
            .iter()
            .map(|r| match r {
                PeekRow::Entry { path, depth, .. } => format!("{depth}:{path}"),
                PeekRow::LineageGroup { label, depth, .. } => format!("{depth}:<{label}>"),
                PeekRow::State { message, depth, .. } => format!("{depth}:[{message}]"),
            })
            .collect()
    }

    fn tree(
        expanded: &ExpandedPaths,
        capability: PeekCapability,
        listings: &HashMap<&str, Level<()>>,
    ) -> PeekRows<()> {
        flatten(
            "/r",
            vec![
                child("/r/a", true),
                child("/r/b", true),
                child("/r/z.txt", false),
            ],
            expanded,
            capability,
            false,
            None,
            |p| listings.get(p).cloned(),
        )
    }

    #[test]
    fn toggling_opens_and_closes_and_evicts_the_oldest_past_the_cap() {
        let mut e = ExpandedPaths::default();
        assert!(e.toggle("/a"));
        assert!(!e.toggle("/a"));
        assert!(e.is_empty());
        for i in 0..=EXPANDED_CAP {
            e.toggle(&format!("/d{i}"));
        }
        assert_eq!(e.len(), EXPANDED_CAP);
        assert!(!e.contains("/d0"), "the oldest opening is forgotten");
        assert!(e.contains(&format!("/d{EXPANDED_CAP}")));
    }

    #[test]
    fn prune_forgets_branches_whose_folder_left_the_listing() {
        let mut e = ExpandedPaths::default();
        for p in ["/r/a", "/r/a/n", "/r/b", "/other/x"] {
            e.toggle(p);
        }
        // `a` was renamed: the listing of /r now has b only.
        e.prune("/r", &HashSet::from(["/r/b".to_string()]));
        assert_eq!(e.paths(), ["/r/b", "/other/x"]);
        // A listing of /r/b says nothing about /r/b itself.
        e.prune("/r/b", &HashSet::new());
        assert!(e.contains("/r/b"));
    }

    #[test]
    fn each_entry_knows_its_position_among_its_siblings() {
        let mut e = ExpandedPaths::default();
        e.toggle("/r/a");
        let listings = HashMap::from([(
            "/r/a",
            Level::Loaded(vec![child("/r/a/n", true), child("/r/a/f.txt", false)]),
        )]);
        let rows = tree(&e, PeekCapability::Tree, &listings);
        let sets: Vec<_> = rows
            .rows
            .iter()
            .filter_map(|r| match r {
                PeekRow::Entry { path, set, .. } => Some((path.as_str(), *set)),
                PeekRow::LineageGroup { .. } | PeekRow::State { .. } => None,
            })
            .collect();
        assert_eq!(
            sets,
            [
                ("/r/a", (1, 3)),
                ("/r/a/n", (1, 2)),
                ("/r/a/f.txt", (2, 2)),
                ("/r/b", (2, 3)),
                ("/r/z.txt", (3, 3)),
            ]
        );
    }

    #[test]
    fn flatten_nests_open_levels_with_status_rows_and_groups() {
        let mut e = ExpandedPaths::default();
        e.toggle("/r/a");
        e.toggle("/r/a/n");
        e.toggle("/r/b");
        let listings = HashMap::from([
            (
                "/r/a",
                Level::Loaded(vec![child("/r/a/n", true), child("/r/a/f.txt", false)]),
            ),
            ("/r/a/n", Level::Loaded(vec![])),
            ("/r/b", Level::Error("Permission denied".into())),
        ]);
        let rows = tree(&e, PeekCapability::Tree, &listings);
        assert_eq!(
            entry_paths(&rows),
            [
                "0:/r/a",
                "1:/r/a/n",
                "2:[Empty folder]",
                "1:/r/a/f.txt",
                "0:/r/b",
                "1:[Can't open folder: Permission denied]",
                "0:/r/z.txt"
            ]
        );
        assert_eq!(rows.entry_count(), 5, "status rows are not entries");
        assert_eq!(rows.entry_rows, [0, 1, 3, 4, 6]);
        assert_eq!(
            rows.groups,
            [
                PeekGroup {
                    path: "/r/a".into(),
                    depth: 0,
                    start_row: 1,
                    end_row: 4
                },
                PeekGroup {
                    path: "/r/a/n".into(),
                    depth: 1,
                    start_row: 2,
                    end_row: 3
                },
                PeekGroup {
                    path: "/r/b".into(),
                    depth: 0,
                    start_row: 5,
                    end_row: 6
                },
            ]
        );
        assert_eq!(rows.open, ["/r/a", "/r/a/n", "/r/b"]);
    }

    #[test]
    fn loading_shows_only_after_the_delay_and_tiles_peek_only_the_top_level() {
        let mut e = ExpandedPaths::default();
        e.toggle("/r/a");
        e.toggle("/r/a/n");
        let quiet = HashMap::from([("/r/a", Level::Loading { show: false })]);
        assert_eq!(
            entry_paths(&tree(&e, PeekCapability::Tree, &quiet)),
            ["0:/r/a", "0:/r/b", "0:/r/z.txt"]
        );
        let slow = HashMap::from([("/r/a", Level::Loading { show: true })]);
        assert_eq!(
            entry_paths(&tree(&e, PeekCapability::Tree, &slow))[1],
            "1:[Loading\u{2026}]"
        );
        let loaded = HashMap::from([
            ("/r/a", Level::Loaded(vec![child("/r/a/n", true)])),
            ("/r/a/n", Level::Loaded(vec![child("/r/a/n/x", false)])),
        ]);
        assert_eq!(
            entry_paths(&tree(&e, PeekCapability::TopLevel, &loaded)),
            ["0:/r/a", "1:/r/a/n", "0:/r/b", "0:/r/z.txt"],
            "a panel's subfolder is a leaf"
        );
        assert_eq!(
            entry_paths(&tree(&e, PeekCapability::None, &loaded)).len(),
            3,
            "no capability, no peeks"
        );
    }

    #[test]
    fn filtered_empty_peek_reads_no_matching_items() {
        let mut e = ExpandedPaths::default();
        e.toggle("/r/a");
        let rows = flatten(
            "/r",
            vec![child("/r/a", true)],
            &e,
            PeekCapability::Tree,
            true,
            None,
            |_| Some(Level::Loaded(vec![])),
        );
        assert_eq!(entry_paths(&rows), ["0:/r/a", "1:[No matching items]"]);
    }

    #[test]
    fn click_policy_and_notice() {
        assert!(should_toggle_on_row_click(false, true, true, false, false));
        assert!(
            !should_toggle_on_row_click(true, true, true, false, false),
            "carets own toggling"
        );
        assert!(
            !should_toggle_on_row_click(false, false, true, false, false),
            "files never expand"
        );
        assert!(
            !should_toggle_on_row_click(false, true, true, true, false),
            "modifier clicks select"
        );
        assert!(
            !should_toggle_on_row_click(false, true, false, false, false),
            "ineligible pane"
        );
        assert!(
            !should_toggle_on_row_click(false, true, true, false, true),
            "a drag end"
        );
        assert_eq!(
            caretless_double_click_notice(Some("Enter")),
            "Double-click is disabled while peek carets are off. Use Enter to navigate into folders."
        );
        assert!(caretless_double_click_notice(None).contains("Use Open in the context menu"));
        let mut cooldown = NoticeCooldown::default();
        let t = Instant::now();
        assert!(cooldown.admit(t));
        assert!(!cooldown.admit(t + Duration::from_secs(59)));
        assert!(
            !cooldown.admit(t + Duration::from_secs(59)),
            "suppressed gestures do not postpone"
        );
        assert!(cooldown.admit(t + Duration::from_secs(60)));
    }

    #[test]
    fn capability_and_command_targets() {
        assert_eq!(
            peek_capability(false, true, ViewMode::Details),
            PeekCapability::None
        );
        assert_eq!(
            peek_capability(true, false, ViewMode::Details),
            PeekCapability::None
        );
        assert_eq!(
            peek_capability(true, true, ViewMode::List),
            PeekCapability::Tree
        );
        assert_eq!(
            peek_capability(true, true, ViewMode::Tiles),
            PeekCapability::TopLevel
        );
        let folder = TreePlace {
            path: "/r/a".into(),
            parent: "/r".into(),
            depth: 0,
            is_dir: true,
        };
        let child = TreePlace {
            path: "/r/a/f".into(),
            parent: "/r/a".into(),
            depth: 1,
            is_dir: false,
        };
        let nested_dir = TreePlace {
            path: "/r/a/n".into(),
            parent: "/r/a".into(),
            depth: 1,
            is_dir: true,
        };
        let root_file = TreePlace {
            path: "/r/z".into(),
            parent: "/r".into(),
            depth: 0,
            is_dir: false,
        };
        let target = |c, p| resolve_peek_command_target(c, Some(p));
        assert_eq!(
            target(PeekCapability::Tree, &folder).as_deref(),
            Some("/r/a")
        );
        assert_eq!(
            target(PeekCapability::Tree, &child).as_deref(),
            Some("/r/a")
        );
        assert_eq!(
            target(PeekCapability::Tree, &nested_dir).as_deref(),
            Some("/r/a/n")
        );
        assert_eq!(
            target(PeekCapability::TopLevel, &nested_dir).as_deref(),
            Some("/r/a")
        );
        assert_eq!(target(PeekCapability::Tree, &root_file), None);
        assert_eq!(target(PeekCapability::None, &folder), None);
        assert_eq!(resolve_peek_escape(Some(&child)).as_deref(), Some("/r/a"));
        assert_eq!(resolve_peek_escape(Some(&folder)), None);
        assert_eq!(resolve_peek_escape(None), None);
    }

    #[test]
    fn covered_children_reduce_to_their_folder() {
        let roots = operation_roots(&["/r/a".into(), "/r/a/f".into(), "/r/ab".into()]);
        assert_eq!(roots, ["/r/a", "/r/ab"]);
    }

    #[test]
    fn watches_prefer_the_newest_openings() {
        let mut e = ExpandedPaths::default();
        for p in ["/a", "/b", "/c"] {
            e.toggle(p);
        }
        let reachable: Vec<String> = ["/a", "/b", "/c"].map(String::from).to_vec();
        assert_eq!(choose_peek_watches(&reachable, &e, 2), ["/c", "/b"]);
    }

    #[test]
    fn filter_keeps_folders_on_the_path_to_a_bounded_match() {
        let entry = |path: &str, is_dir: bool| ScanEntry {
            path: path.into(),
            name_lower: paths::basename(path).to_lowercase(),
            is_dir,
            hidden: paths::basename(path).starts_with('.'),
        };
        let listings: HashMap<&str, Vec<ScanEntry>> = HashMap::from([
            (
                "/r/src",
                vec![
                    entry("/r/src/components", true),
                    entry("/r/src/App.tsx", false),
                ],
            ),
            (
                "/r/src/components",
                vec![
                    entry("/r/src/components/Modal", true),
                    entry("/r/src/components/Button", true),
                ],
            ),
            (
                "/r/src/components/Modal",
                vec![entry("/r/src/components/Modal/Modal.tsx", false)],
            ),
            ("/r/src/components/Button", vec![]),
            ("/r/deep", vec![entry("/r/deep/a", true)]),
            ("/r/deep/a", vec![entry("/r/deep/a/b", true)]),
            ("/r/deep/a/b", vec![entry("/r/deep/a/b/c", true)]),
            ("/r/deep/a/b/c", vec![entry("/r/deep/a/b/c/modal", false)]),
            ("/r/hid", vec![entry("/r/hid/.modal", false)]),
        ]);
        let lookup = |p: &str| listings.get(p).map(Vec::as_slice);
        let keeps = filter_keeps(
            [
                ("/r/src", true),
                ("/r/deep", true),
                ("/r/hid", true),
                ("/r/x.txt", false),
            ],
            &lookup,
            "Modal",
            false,
            FILTER_MAX_DEPTH,
        );
        let mut sorted: Vec<_> = keeps.into_iter().collect();
        sorted.sort();
        assert_eq!(
            sorted,
            ["/r/src", "/r/src/components", "/r/src/components/Modal"]
        );
        let deeper = filter_keeps([("/r/deep", true)], &lookup, "modal", false, 4);
        assert!(deeper.contains("/r/deep"), "within a larger budget");
        let hidden = filter_keeps([("/r/hid", true)], &lookup, "modal", true, 3);
        assert!(hidden.contains("/r/hid"), "hidden matches count when shown");
        assert!(filter_keeps([("/r/src", true)], &lookup, "  ", false, 3).is_empty());
    }

    #[test]
    fn archive_roots_refuse_two_members_with_one_name() {
        let roots = vec!["/r/a/same.txt".to_string(), "/r/b/same.txt".to_string()];
        assert_eq!(archive_roots(roots, false), Err(SAME_NAME_ARCHIVE));
        let distinct = vec!["/r/a/one.txt".to_string(), "/r/b/two.txt".to_string()];
        assert_eq!(archive_roots(distinct.clone(), false), Ok(distinct));
        // Case differs: distinct on Linux, one name on Windows.
        let cased = vec!["/r/a/Same.txt".to_string(), "/r/b/same.txt".to_string()];
        assert!(archive_roots(cased.clone(), false).is_ok());
        assert_eq!(archive_roots(cased, true), Err(SAME_NAME_ARCHIVE));
        assert_eq!(archive_roots(Vec::new(), false), Ok(Vec::new()));
    }

    #[test]
    fn operation_roots_drop_covered_paths_in_any_order_and_keep_siblings() {
        let sel: Vec<String> = ["/r/a/x", "/r/a-c", "/r/a", "/r/a-c/y", "/r/b", "/r/a/x/z"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(operation_roots(&sel), ["/r/a-c", "/r/a", "/r/b"]);
        // Large selections stay fast (was quadratic).
        let many: Vec<String> = (0..20_000).map(|i| format!("/r/f{i}")).collect();
        assert_eq!(operation_roots(&many).len(), 20_000);
    }

    /// A folder's line runs past an open child's own rows and stops at its
    /// last child, not at the last row under it.
    #[test]
    fn a_branch_ends_at_its_folders_last_child() {
        let row = |depth| PeekRow::<()>::State {
            parent: String::new(),
            depth,
            message: String::new(),
        };
        let group = |depth, start_row, end_row| PeekGroup {
            path: String::new(),
            depth,
            start_row,
            end_row,
        };
        // a/ [ b/ [ x, y ], c/ [ z ] ], d
        let rows = PeekRows {
            rows: [0, 1, 2, 2, 1, 2, 0].map(row).into(),
            groups: vec![group(0, 1, 6), group(1, 2, 4), group(1, 5, 6)],
            entry_rows: Vec::new(),
            open: Vec::new(),
        };
        use BranchEnd::{Below, Here};
        let at: Vec<_> = (0..7).map(|i| branches(&rows, i)).collect();
        assert_eq!(
            at,
            [
                vec![],
                vec![(0, Below)],
                vec![(0, Below), (1, Below)],
                vec![(0, Below), (1, Here)],
                vec![(0, Here)],
                vec![(1, Here)],
                vec![],
            ]
        );
    }
}
