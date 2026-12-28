//! Window session persistence, closed-surface history and restore rules
//! (`window-tabs-persistence.ts`, `closed-panes.ts`, `closed-tabs.ts`, #229).
//!
//! Pure data and validation only — no GPUI, no I/O. Persisted sessions and
//! closed-tab snapshots live in `model::store::Store` (`gpui-state.json`);
//! transient peeks stay in memory only.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::domain::folder_peek::ExpandedPaths;
use crate::domain::navigation::ViewMode;
use crate::domain::pane_tree::{Node, Side, MAX_RATIO, MIN_RATIO};

pub const MAX_CLOSED_TABS: usize = 20;
pub const MAX_CLOSED_PANES: usize = 20;
pub const MAX_PERSISTED_WINDOWS: usize = 64;
pub const MAX_PERSISTED_TABS: usize = 4096;
pub const MAX_LAYOUT_DEPTH: usize = 64;
pub const MAX_TOTAL_LAYOUT_NODES: usize = 8192;
const MAX_PATH_BYTES: usize = 8192;

/// A persisted pane: its folder, view and commit graph's repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLeaf {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_graph: Option<String>,
    /// The plugin file view chosen for the pane (`fileView`); empty when the
    /// pane chose its own views over the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_view: Option<String>,
    /// The pane's own choice to show or hide its address bar (#2387).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address_bar: Option<bool>,
    /// The pane shows the home screen, opened from `path` (#2488).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
}

/// One persisted pane layout tree.
pub type SavedNode = Node<SavedLeaf>;

fn valid_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= MAX_PATH_BYTES && !path.contains('\0')
}

impl SavedNode {
    pub fn leaf(path: impl Into<String>) -> Self {
        Node::Leaf(SavedLeaf {
            path: path.into(),
            view: None,
            git_graph: None,
            file_view: None,
            address_bar: None,
            home: false,
        })
    }

    /// Validates depth, node budget, paths and split ratios.
    pub fn normalize(self, depth: usize, budget: &mut usize) -> Option<Self> {
        if depth > MAX_LAYOUT_DEPTH || *budget == 0 {
            return None;
        }
        *budget -= 1;
        match self {
            Node::Leaf(leaf) => valid_path(&leaf.path).then(|| {
                Node::Leaf(SavedLeaf {
                    git_graph: leaf.git_graph.filter(|g| valid_path(g)),
                    file_view: leaf.file_view.filter(|v| v.len() <= 256),
                    ..leaf
                })
            }),
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                if !ratio.is_finite() {
                    return None;
                }
                let first = first.normalize(depth + 1, budget)?;
                let second = second.normalize(depth + 1, budget)?;
                Some(Node::Split {
                    axis,
                    ratio: ratio.clamp(MIN_RATIO, MAX_RATIO),
                    first: Box::new(first),
                    second: Box::new(second),
                })
            }
        }
    }
}

/// One persisted explorer tab (its split tree and active leaf index).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTab {
    pub layout: SavedNode,
    #[serde(default)]
    pub active_leaf: usize,
    /// A split tab's custom name (`renameTab`, #228).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl SavedTab {
    /// Whether it shows home screens alone: there is no folder to reopen.
    pub fn is_home(&self) -> bool {
        let mut homes = true;
        let _ = self.layout.clone().map(&mut |leaf| homes &= leaf.home);
        homes
    }

    pub fn single(path: impl Into<String>, view: Option<ViewMode>) -> Self {
        Self {
            layout: Node::Leaf(SavedLeaf {
                path: path.into(),
                view,
                git_graph: None,
                file_view: None,
                address_bar: None,
                home: false,
            }),
            active_leaf: 0,
            name: None,
        }
    }

    fn active(&self) -> Option<&SavedLeaf> {
        let leaves = self.layout.leaves();
        leaves.get(self.active_leaf).or(leaves.first()).copied()
    }

    pub fn active_path(&self) -> &str {
        self.active().map_or("", |leaf| &leaf.path)
    }

    pub fn active_view(&self) -> Option<ViewMode> {
        self.active()?.view
    }

    /// Replaces the active leaf's path (used when a CLI path overrides the
    /// primary restored window's active folder).
    pub fn with_override_path(self, path: &str) -> Self {
        let count = self.layout.leaves().len();
        let active = Some(self.active_leaf).filter(|a| *a < count).unwrap_or(0);
        let mut index = 0;
        let layout = self.layout.map(&mut |mut leaf| {
            if index == active {
                leaf.path = path.to_string();
            }
            index += 1;
            leaf
        });
        Self { layout, ..self }
    }

    pub fn normalize(self, budget: &mut usize) -> Option<Self> {
        let layout = self.layout.normalize(0, budget)?;
        let count = layout.leaves().len();
        let active_leaf = if self.active_leaf < count {
            self.active_leaf
        } else {
            0
        };
        let name = self
            .name
            .and_then(|n| crate::domain::titlebar::tab_name(&n));
        Some(Self {
            layout,
            active_leaf,
            name,
        })
    }
}

/// Where a window was (#2296), in logical pixels as its platform counts
/// them: from the display's corner on macOS, from the desktop's elsewhere.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedFrame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Maximized; the rest is then the size it restores to.
    #[serde(default)]
    pub maximized: bool,
    /// The display it was on, by the platform's lasting id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

impl SavedFrame {
    /// The frame shrunk and moved only as far as it takes to lie wholly in
    /// `area` (`[x, y, width, height]`), a display without its taskbar.
    pub fn within(self, area: [f32; 4]) -> Self {
        let fit = |at: f32, len: f32, start: f32, room: f32| {
            let len = len.min(room);
            (at.min(start + room - len).max(start), len)
        };
        let (x, width) = fit(self.x, self.width, area[0], area[2]);
        let (y, height) = fit(self.y, self.height, area[1], area[3]);
        Self {
            x,
            y,
            width,
            height,
            ..self
        }
    }

    fn usable(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|v| v.is_finite())
            && self.width >= 1.0
            && self.height >= 1.0
    }
}

/// One persisted window: its ordered tabs, active tab index and frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindow {
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<SavedFrame>,
}

impl SavedWindow {
    pub fn single(tab: SavedTab) -> Self {
        Self {
            tabs: vec![tab],
            active_tab: 0,
            frame: None,
        }
    }

    pub fn active_path(&self) -> &str {
        self.tabs
            .get(self.active_tab)
            .or_else(|| self.tabs.first())
            .map_or("", SavedTab::active_path)
    }

    pub fn active_view(&self) -> Option<ViewMode> {
        self.tabs
            .get(self.active_tab)
            .or_else(|| self.tabs.first())
            .and_then(SavedTab::active_view)
    }

    pub fn with_override_path(mut self, path: &str) -> Self {
        let idx = self.active_tab.min(self.tabs.len().saturating_sub(1));
        if let Some(tab) = self.tabs.get_mut(idx) {
            let owned = std::mem::replace(tab, SavedTab::single(path, None));
            *tab = owned.with_override_path(path);
        }
        self
    }

    pub fn normalize(self, budget: &mut usize) -> Option<Self> {
        if self.tabs.len() > MAX_PERSISTED_TABS {
            return None;
        }
        let mut tabs = Vec::with_capacity(self.tabs.len());
        for tab in self.tabs {
            if let Some(valid) = tab.normalize(budget) {
                tabs.push(valid);
            }
        }
        if tabs.is_empty() {
            return None;
        }
        let active_tab = if self.active_tab < tabs.len() {
            self.active_tab
        } else {
            0
        };
        Some(Self {
            tabs,
            active_tab,
            frame: self.frame.filter(SavedFrame::usable),
        })
    }
}

/// The most saved workspaces kept (`MAX_WORKSPACES`).
pub const MAX_WORKSPACES: usize = 20;

/// A named snapshot of a tab layout (`workspaces.svelte.ts`, #228/#229):
/// renaming a split tab saves it, and "Workspaces: Open..." restores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWorkspace {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub state: SavedWindow,
}

/// `normalizeWorkspaces`: the first `MAX_WORKSPACES` well-formed entries
/// with unique ids and non-empty names, whose layouts share one node
/// budget; an entry whose layout normalizes to nothing is dropped.
pub fn normalize_workspaces(list: Vec<SavedWorkspace>) -> Vec<SavedWorkspace> {
    let mut budget = MAX_TOTAL_LAYOUT_NODES;
    let mut ids = std::collections::HashSet::new();
    let mut out = Vec::new();
    for w in list.into_iter().take(MAX_WORKSPACES) {
        if w.id.is_empty() || w.name.is_empty() || ids.contains(&w.id) {
            continue;
        }
        let Some(state) = w.state.normalize(&mut budget) else {
            continue;
        };
        ids.insert(w.id.clone());
        out.push(SavedWorkspace { state, ..w });
    }
    out
}

/// `workspacesStore.save`: a workspace of that name takes the new layout;
/// otherwise a new one goes first and the list keeps its newest
/// `MAX_WORKSPACES`. Returns the saved workspace's id.
pub fn save_workspace(
    list: &mut Vec<SavedWorkspace>,
    name: &str,
    state: SavedWindow,
    now: i64,
) -> String {
    if let Some(existing) = list.iter_mut().find(|w| w.name == name) {
        existing.updated_at = now;
        existing.state = state;
        return existing.id.clone();
    }
    let id = (0u64..)
        .map(|n| format!("ws-{now}-{n}"))
        .find(|id| list.iter().all(|w| &w.id != id))
        .expect("an unused id");
    list.insert(
        0,
        SavedWorkspace {
            id: id.clone(),
            name: name.to_string(),
            created_at: now,
            updated_at: now,
            state,
        },
    );
    list.truncate(MAX_WORKSPACES);
    id
}

/// `workspacesStore.rename`: the workspace `id` takes `name` (trimmed;
/// a blank name changes nothing) and is marked updated.
pub fn rename_workspace(list: &mut [SavedWorkspace], id: &str, name: &str, now: i64) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    if let Some(w) = list.iter_mut().find(|w| w.id == id) {
        w.name = name.to_string();
        w.updated_at = now;
    }
}

/// `workspacesStore.remove`.
pub fn remove_workspace(list: &mut Vec<SavedWorkspace>, id: &str) {
    list.retain(|w| w.id != id);
}

/// `WorkspaceDialog.svelte`'s `.workspace-meta`: the tab count and when it
/// was last saved, as `toLocaleDateString(undefined, { month: "short",
/// day: "numeric", hour: "2-digit", minute: "2-digit" })` writes it in
/// English (`3 tabs · Dec 14, 03:15 PM`); `updated` is local time.
pub fn workspace_meta(w: &SavedWorkspace, updated: chrono::NaiveDateTime) -> String {
    let n = w.state.tabs.len();
    let plural = if n == 1 { "" } else { "s" };
    format!(
        "{n} tab{plural} \u{b7} {}",
        updated.format("%b %-d, %I:%M %p")
    )
}

/// Validates and bounds a persisted multi-window session.
pub fn normalize_session(windows: Vec<SavedWindow>) -> Vec<SavedWindow> {
    let mut budget = MAX_TOTAL_LAYOUT_NODES;
    windows
        .into_iter()
        .take(MAX_PERSISTED_WINDOWS)
        .filter_map(|w| w.normalize(&mut budget))
        .collect()
}

/// One closed tab (or closed window) snapshot for Ctrl+Shift+T restoration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedTabRecord {
    /// The closed tab (or active tab when `from_closed_window`).
    pub tab: SavedTab,
    /// Strip index where the tab was closed.
    #[serde(default)]
    pub closed_at: usize,
    /// True when closing this tab/window closed the whole window (`d9c8e661a`).
    #[serde(default)]
    pub from_closed_window: bool,
    /// Full window tabs when a multi-tab window closed as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_tabs: Option<SavedWindow>,
    /// Monotonic sequence number for ordering against closed panes (#229).
    #[serde(default)]
    pub closed_seq: u64,
}

impl ClosedTabRecord {
    pub fn normalize(self) -> Option<Self> {
        let mut budget = MAX_TOTAL_LAYOUT_NODES;
        let tab = self.tab.normalize(&mut budget)?;
        let window_tabs = self.window_tabs.and_then(|w| w.normalize(&mut budget));
        Some(Self {
            tab,
            closed_at: self.closed_at,
            from_closed_window: self.from_closed_window,
            window_tabs,
            closed_seq: self.closed_seq,
        })
    }
}

/// Validates and caps a persisted closed-tab stack.
pub fn normalize_closed_tabs(records: Vec<ClosedTabRecord>) -> Vec<ClosedTabRecord> {
    let valid: Vec<ClosedTabRecord> = records
        .into_iter()
        .filter_map(ClosedTabRecord::normalize)
        .collect();
    if valid.len() > MAX_CLOSED_TABS {
        valid[valid.len() - MAX_CLOSED_TABS..].to_vec()
    } else {
        valid
    }
}

/// One closed split pane, restorable into its tab while that tab still lives
/// in the same window (#229).
#[derive(Debug, Clone, PartialEq)]
pub struct ClosedPaneRecord {
    pub tab_id: u64,
    /// Leaves of the sibling subtree this pane was split against.
    pub sibling_leaves: Vec<u64>,
    pub side: Side,
    pub ratio: f32,
    pub path: String,
    pub view: ViewMode,
    pub file_view: Option<String>,
    pub address_bar: Option<bool>,
    pub peeks: ExpandedPaths,
    pub closed_seq: u64,
}

/// Pushes a closed pane onto the per-window stack, capping at `MAX_CLOSED_PANES`.
pub fn push_closed_pane(stack: &mut Vec<ClosedPaneRecord>, record: ClosedPaneRecord) {
    stack.push(record);
    if stack.len() > MAX_CLOSED_PANES {
        let excess = stack.len() - MAX_CLOSED_PANES;
        stack.drain(..excess);
    }
}

/// Whether the newest closed pane closed at or after the newest closed tab
/// (`prefersPaneRestore`, #229).
pub fn prefers_pane_restore(pane_seq: Option<u64>, tab_seq: Option<u64>) -> bool {
    matches!(pane_seq, Some(p) if p >= tab_seq.unwrap_or(0))
}

/// Avoids stacking an identical closed-window record if close fires twice
/// (`repeatsWindowClose`).
pub fn repeats_window_close(top: Option<&ClosedTabRecord>, next: &ClosedTabRecord) -> bool {
    let Some(top) = top else {
        return false;
    };
    top.from_closed_window
        && next.from_closed_window
        && top.tab.active_path() == next.tab.active_path()
        && top.closed_at == next.closed_at
        && top.window_tabs == next.window_tabs
}

/// A closed tab taken out of the stack, with its Folder Peek expansions.
pub type ClosedTab = (ClosedTabRecord, Vec<ExpandedPaths>);

/// App-wide bounded LIFO stack of recently closed tabs and windows, plus
/// transient in-memory Folder Peek expansions per entry.
#[derive(Debug, Clone, Default)]
pub struct ClosedTabStack {
    records: Vec<ClosedTabRecord>,
    peeks: HashMap<u64, Vec<ExpandedPaths>>,
    next_seq: u64,
}

impl ClosedTabStack {
    pub fn from_persisted(records: Vec<ClosedTabRecord>) -> Self {
        let records = normalize_closed_tabs(records);
        let max_seq = records.iter().map(|r| r.closed_seq).max().unwrap_or(0);
        Self {
            records,
            peeks: HashMap::new(),
            next_seq: max_seq,
        }
    }

    /// Allocates the next monotonic close sequence across panes, tabs and
    /// windows in this process.
    pub fn next_seq(&mut self) -> u64 {
        self.next_seq += 1;
        self.next_seq
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn peek(&self) -> Option<&ClosedTabRecord> {
        self.records.last()
    }

    pub fn records(&self) -> &[ClosedTabRecord] {
        &self.records
    }

    /// Pushes a record (deduplicating repeated window closes) and caps the
    /// stack at `MAX_CLOSED_TABS`. Returns `true` if pushed.
    pub fn push(&mut self, mut record: ClosedTabRecord, peeks: Vec<ExpandedPaths>) -> bool {
        if repeats_window_close(self.records.last(), &record) {
            return false;
        }
        if record.closed_seq == 0 {
            record.closed_seq = self.next_seq();
        } else {
            self.next_seq = self.next_seq.max(record.closed_seq);
        }
        let seq = record.closed_seq;
        self.records.push(record);
        if !peeks.is_empty() {
            self.peeks.insert(seq, peeks);
        }
        if self.records.len() > MAX_CLOSED_TABS {
            let excess = self.records.len() - MAX_CLOSED_TABS;
            for dropped in self.records.drain(..excess) {
                self.peeks.remove(&dropped.closed_seq);
            }
        }
        true
    }

    pub fn pop(&mut self) -> Option<ClosedTab> {
        self.take_at(self.records.len().checked_sub(1)?)
    }

    /// Takes `record` out, wherever it is in the stack.
    pub fn take(&mut self, record: &ClosedTabRecord) -> Option<ClosedTab> {
        self.take_at(self.records.iter().rposition(|r| r == record)?)
    }

    fn take_at(&mut self, index: usize) -> Option<ClosedTab> {
        let record = self.records.remove(index);
        let peeks = self.peeks.remove(&record.closed_seq).unwrap_or_default();
        Some((record, peeks))
    }

    /// The latest record of each folder, latest first, `limit` at most: what
    /// a list of closed tabs shows, where the stack may hold a folder often.
    pub fn latest_by_folder(&self, limit: usize) -> Vec<ClosedTabRecord> {
        let mut seen = std::collections::HashSet::new();
        (self.records.iter().rev())
            .filter(|r| seen.insert(crate::domain::paths::directory_key(r.tab.active_path())))
            .take(limit)
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    fn workspace_state(path: &str) -> SavedWindow {
        SavedWindow::single(SavedTab::single(path, None))
    }

    #[test]
    fn saving_a_workspace_updates_by_name_and_keeps_the_newest_twenty() {
        let mut list = Vec::new();
        let first = save_workspace(&mut list, "A", workspace_state("/a"), 1);
        let again = save_workspace(&mut list, "A", workspace_state("/b"), 2);
        assert_eq!(first, again, "the same name updates in place");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].state.active_path(), "/b");
        assert_eq!((list[0].created_at, list[0].updated_at), (1, 2));
        for i in 0..30 {
            save_workspace(&mut list, &format!("W{i}"), workspace_state("/w"), 3);
        }
        assert_eq!(list.len(), MAX_WORKSPACES);
        assert_eq!(list[0].name, "W29", "newest first");
        let ids: std::collections::HashSet<_> = list.iter().map(|w| &w.id).collect();
        assert_eq!(
            ids.len(),
            list.len(),
            "ids stay unique within one millisecond"
        );
    }

    #[test]
    fn workspaces_rename_by_id_and_delete() {
        let mut list = Vec::new();
        let a = save_workspace(&mut list, "A", workspace_state("/a"), 1);
        let b = save_workspace(&mut list, "B", workspace_state("/b"), 2);
        rename_workspace(&mut list, &a, "  Work  ", 5);
        let names: Vec<_> = list.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["B", "Work"], "renamed in place, trimmed");
        assert_eq!(list[1].updated_at, 5);
        rename_workspace(&mut list, &b, "   ", 6);
        assert_eq!(
            (list[0].name.as_str(), list[0].updated_at),
            ("B", 2),
            "blank keeps it"
        );
        rename_workspace(&mut list, "nope", "X", 7);
        remove_workspace(&mut list, &b);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, a);
        remove_workspace(&mut list, "nope");
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn workspace_meta_counts_tabs_and_dates_the_last_save() {
        let mut list = Vec::new();
        save_workspace(&mut list, "A", workspace_state("/a"), 1);
        let at = |h, m| {
            chrono::NaiveDate::from_ymd_opt(2026, 12, 4)
                .unwrap()
                .and_hms_opt(h, m, 0)
                .unwrap()
        };
        assert_eq!(
            workspace_meta(&list[0], at(15, 5)),
            "1 tab \u{b7} Dec 4, 03:05 PM"
        );
        let tab = list[0].state.tabs[0].clone();
        list[0].state.tabs.push(tab);
        assert_eq!(
            workspace_meta(&list[0], at(0, 30)),
            "2 tabs \u{b7} Dec 4, 12:30 AM"
        );
    }

    #[test]
    fn malformed_workspaces_are_dropped_on_load() {
        let good = |id: &str, name: &str| SavedWorkspace {
            id: id.into(),
            name: name.into(),
            created_at: 0,
            updated_at: 0,
            state: workspace_state("/ok"),
        };
        let mut bad_layout = good("b", "Bad");
        bad_layout.state = workspace_state("");
        let list = vec![
            good("a", "One"),
            good("a", "Duplicate id"),
            good("", "No id"),
            good("c", ""),
            bad_layout,
            good("d", "Two"),
        ];
        let names: Vec<_> = normalize_workspaces(list)
            .into_iter()
            .map(|w| w.name)
            .collect();
        assert_eq!(names, ["One", "Two"]);
        let many: Vec<_> = (0..100).map(|i| good(&i.to_string(), "x")).collect();
        assert_eq!(normalize_workspaces(many).len(), MAX_WORKSPACES);
    }

    use super::*;
    use crate::domain::pane_tree::Axis;

    #[test]
    fn saved_node_clamps_ratios_and_rejects_malformed_trees() {
        let tree = SavedNode::Split {
            axis: Axis::Row,
            ratio: 0.01,
            first: Box::new(SavedNode::leaf("/a")),
            second: Box::new(SavedNode::leaf("/b")),
        };
        let mut budget = MAX_TOTAL_LAYOUT_NODES;
        let normalized = tree.normalize(0, &mut budget).unwrap();
        assert_eq!(
            normalized
                .leaves()
                .iter()
                .map(|l| l.path.as_str())
                .collect::<Vec<_>>(),
            ["/a", "/b"]
        );
        match normalized {
            SavedNode::Split { ratio, .. } => assert_eq!(ratio, MIN_RATIO),
            _ => panic!("split expected"),
        }

        // Non-finite ratio and NUL/empty paths are rejected.
        let bad_ratio = SavedNode::Split {
            axis: Axis::Column,
            ratio: f32::NAN,
            first: Box::new(SavedNode::leaf("/a")),
            second: Box::new(SavedNode::leaf("/b")),
        };
        assert!(bad_ratio.normalize(0, &mut budget).is_none());
        assert!(SavedNode::leaf("").normalize(0, &mut budget).is_none());
        assert!(SavedNode::leaf("/a\0b").normalize(0, &mut budget).is_none());

        // Deeply nested trees beyond MAX_LAYOUT_DEPTH are rejected.
        let mut deep = SavedNode::leaf("/leaf");
        for _ in 0..=MAX_LAYOUT_DEPTH {
            deep = SavedNode::Split {
                axis: Axis::Row,
                ratio: 0.5,
                first: Box::new(deep),
                second: Box::new(SavedNode::leaf("/s")),
            };
        }
        let mut deep_budget = MAX_TOTAL_LAYOUT_NODES;
        assert!(deep.normalize(0, &mut deep_budget).is_none());
    }

    /// The document `gpui-state.json` holds: a saved session reads back
    /// and is written again key for key.
    #[test]
    fn a_saved_tab_keeps_its_document_format() {
        let doc = serde_json::json!({
            "layout": {
                "type": "split", "axis": "row", "ratio": 0.25,
                "first": {"type": "leaf", "path": "/a", "view": "details", "git_graph": "/repo"},
                "second": {
                    "type": "split", "axis": "column", "ratio": 0.5,
                    "first": {"type": "leaf", "path": "/b"},
                    "second": {"type": "leaf", "path": "/c", "view": "tiles"},
                },
            },
            "activeLeaf": 2,
            "name": "Work",
        });
        let tab: SavedTab = serde_json::from_value(doc.clone()).unwrap();
        assert_eq!(
            (tab.active_path(), tab.active_view()),
            ("/c", Some(ViewMode::Tiles))
        );
        assert_eq!(serde_json::to_value(&tab).unwrap(), doc);
        // Keys in any order, nulls, defaults and unknown keys read too.
        let text = r#"{"layout":{"path":"/x","later":1,"view":null,"type":"leaf"}}"#;
        let tab: SavedTab = serde_json::from_str(text).unwrap();
        assert_eq!(tab, SavedTab::single("/x", None));
        for bad in [
            r#"{"layout":{"path":"/x"}}"#,
            r#"{"layout":{"type":"leaf"}}"#,
            r#"{"layout":{"type":"split","axis":"row","ratio":0.5}}"#,
        ] {
            assert!(serde_json::from_str::<SavedTab>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_saved_frame_moves_only_as_far_as_its_display_needs() {
        let frame = |x, y, width, height| SavedFrame {
            x,
            y,
            width,
            height,
            maximized: false,
            display: None,
        };
        // A display left of the main one, under a 40px bar.
        let area = [-1920.0, 40.0, 1920.0, 1040.0];
        let kept = frame(-1800.0, 100.0, 900.0, 600.0);
        assert_eq!(kept.clone().within(area), kept);
        assert_eq!(
            frame(-300.0, 0.0, 900.0, 600.0).within(area),
            frame(-900.0, 40.0, 900.0, 600.0),
            "off the right and top edges"
        );
        assert_eq!(
            frame(5000.0, 5000.0, 4000.0, 3000.0).within(area),
            frame(-1920.0, 40.0, 1920.0, 1040.0),
            "larger than the display"
        );
    }

    #[test]
    fn a_broken_frame_is_dropped_and_its_window_kept() {
        let mut win = SavedWindow::single(SavedTab::single("/home", None));
        win.frame = Some(SavedFrame {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 600.0,
            maximized: false,
            display: None,
        });
        let restored = normalize_session(vec![win]);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].frame, None);
        // A session saved before frames were has no such field.
        let json = serde_json::to_string(&restored[0]).unwrap();
        assert!(!json.contains("frame"), "{json}");
        let old: SavedWindow = serde_json::from_str(&json).unwrap();
        assert_eq!(old.frame, None);
    }

    #[test]
    fn session_override_and_index_clamping() {
        let win = SavedWindow {
            tabs: vec![
                SavedTab::single("/home", Some(ViewMode::Details)),
                SavedTab {
                    layout: SavedNode::Split {
                        axis: Axis::Row,
                        ratio: 0.5,
                        first: Box::new(SavedNode::leaf("/docs")),
                        second: Box::new(SavedNode::leaf("/downloads")),
                    },
                    active_leaf: 99,
                    name: None,
                },
            ],
            active_tab: 50,
            frame: None,
        };
        let normalized = normalize_session(vec![win]);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].active_tab, 0);
        assert_eq!(normalized[0].tabs[1].active_leaf, 0);

        let overridden = normalized[0].clone().with_override_path("/cli");
        assert_eq!(overridden.active_path(), "/cli");
        assert_eq!(overridden.tabs[1].active_path(), "/docs");
    }

    #[test]
    fn closed_stack_caps_deduplicates_window_closes_and_orders_against_panes() {
        let mut stack = ClosedTabStack::default();
        let rec = ClosedTabRecord {
            tab: SavedTab::single("/one", None),
            closed_at: 0,
            from_closed_window: true,
            window_tabs: None,
            closed_seq: 0,
        };
        assert!(stack.push(rec.clone(), Vec::new()));
        assert!(
            !stack.push(rec, Vec::new()),
            "repeated window close is deduplicated"
        );
        assert_eq!(stack.len(), 1);

        let tab_seq = stack.peek().unwrap().closed_seq;
        let pane_seq = stack.next_seq();
        assert!(prefers_pane_restore(Some(pane_seq), Some(tab_seq)));
        assert!(!prefers_pane_restore(Some(tab_seq - 1), Some(tab_seq)));

        for i in 0..(MAX_CLOSED_TABS + 5) {
            stack.push(
                ClosedTabRecord {
                    tab: SavedTab::single(format!("/dir-{i}"), None),
                    closed_at: i,
                    from_closed_window: false,
                    window_tabs: None,
                    closed_seq: 0,
                },
                vec![ExpandedPaths::default()],
            );
        }
        assert_eq!(stack.len(), MAX_CLOSED_TABS);
        let (top, peeks) = stack.pop().unwrap();
        assert_eq!(
            top.tab.active_path(),
            format!("/dir-{}", MAX_CLOSED_TABS + 4)
        );
        assert_eq!(peeks.len(), 1);
    }

    #[test]
    fn a_closed_tab_is_listed_once_a_folder_and_taken_from_anywhere() {
        let mut stack = ClosedTabStack::default();
        for path in ["/a", "/b", "/a", "/c"] {
            let record = ClosedTabRecord {
                tab: SavedTab::single(path, None),
                closed_at: 0,
                from_closed_window: false,
                window_tabs: None,
                closed_seq: 0,
            };
            assert!(stack.push(record, Vec::new()));
        }
        let folders = |stack: &ClosedTabStack, limit| {
            let latest = stack.latest_by_folder(limit).into_iter();
            latest
                .map(|r| r.tab.active_path().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(folders(&stack, 9), ["/c", "/a", "/b"]);
        assert_eq!(folders(&stack, 2), ["/c", "/a"]);
        let b = stack.latest_by_folder(9).swap_remove(2);
        assert_eq!(stack.take(&b).map(|(r, _)| r), Some(b.clone()));
        assert_eq!(stack.take(&b), None, "another window took it");
        assert_eq!(folders(&stack, 9), ["/c", "/a"]);
        assert_eq!(stack.len(), 3);
    }
}
